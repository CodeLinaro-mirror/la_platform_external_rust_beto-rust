// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
//
// you may not use this file except in compliance with the License.
//
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
//
// distributed under the License is distributed on an "AS IS" BASIS,
//
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//
// See the License for the specific language governing permissions and
//
// limitations under the License.
//
//

use super::messages::{self, UP_REGISTER_PATH};
use super::protocol::SharedHttpClient;
use super::stream_packet_io::StreamPacketIO;
use crate::connection::endpoint::protocol::up::messages::PinComparisonEvent;
use crate::connection::endpoint::protocol::{
    ClientConnectionMethod, DeviceLinkStatus, ProtocolImplError, ServerInfo,
};
use common::data_elements::ServiceId;
use crypto_provider::{hkdf::Hkdf, CryptoProvider};
use http3::v1::{new_client, new_client_with_packet_io, Http3Client, Http3Server};
use http3::{Content, Headers, Http3ConnectionEvent, HttpRequest, HttpResponse, Method, PeerInfo};
use log::info;
use log::{debug, error, warn};
use rand::{thread_rng, Rng};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

pub(crate) async fn create_http3_client(
    method: ClientConnectionMethod,
) -> Result<Box<dyn Http3Client>, ProtocolImplError> {
    match method {
        ClientConnectionMethod::ServerInfo(ServerInfo::Udp {
            server_socket_addr,
            local_ip_addr,
        }) => new_client(server_socket_addr, local_ip_addr, http3::AuthMode::Unauthenticated)
            .await
            .map_err(|e| {
                error!("Failed to create Http3Client: {e:?}");
                ProtocolImplError::Http3Error(e.to_string())
            }),
        ClientConnectionMethod::Socket { reader, writer } => {
            let packet_io = StreamPacketIO::new(reader, writer);
            let local_addr =
                SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::new(0, 0, 0, 0)), 0);
            let peer_addr = packet_io.peer_addr();

            new_client_with_packet_io(
                Box::new(packet_io.clone()),
                Box::new(packet_io),
                local_addr,
                peer_addr,
                http3::AuthMode::Unauthenticated,
            )
            .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))
        }
        _ => Err(ProtocolImplError::IoError("Unsupported connection method".to_string())),
    }
}

pub(crate) async fn wait_for_connection(
    client: &mut Box<dyn Http3Client>,
) -> Result<Vec<u8>, ProtocolImplError> {
    loop {
        match client.event().await {
            Some(Http3ConnectionEvent::OnConnected { .. }) => {
                debug!("Client connected");
                let tls_keying_material = client
                    .export_tls_keying_material(32, "DDP_PinBinder")
                    .await
                    .unwrap_or_default();
                return Ok(tls_keying_material);
            }
            Some(_) => {}
            None => {
                return Err(ProtocolImplError::Http3Error(
                    "Connection closed before connected".to_string(),
                ));
            }
        }
    }
}

pub(crate) fn spawn_client_monitor(
    client: Arc<dyn Http3Client>,
    shared_client: SharedHttpClient,
    control_tx: mpsc::Sender<messages::UpControlEvent>,
    status_tx: watch::Sender<DeviceLinkStatus>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            match client.event().await {
                Some(Http3ConnectionEvent::OnControlMessageReceived { message, .. }) => {
                    if let Some(event) = messages::deserialize_up_packet(&message) {
                        let _ = control_tx.send(event).await;
                    }
                }
                Some(Http3ConnectionEvent::OnResponseReceived {
                    stream_id,
                    status,
                    headers,
                    body_reader,
                    ..
                }) => {
                    let sender = {
                        let mut lock = shared_client.lock().await;
                        lock.response_senders.remove(&stream_id)
                    };
                    let body = body_reader.map(Content::File);
                    let response = HttpResponse { status, headers, body };
                    if let Some(sender) = sender {
                        let _ = sender.send(response).await;
                    } else {
                        let mut lock = shared_client.lock().await;
                        let _ = lock.buffered_responses.insert(stream_id, response);
                    }
                }
                Some(Http3ConnectionEvent::OnDisconnected { .. }) => {
                    debug!("Client disconnected");
                    let _ = status_tx.send(DeviceLinkStatus::Disconnected);
                    break;
                }
                None => {
                    let _ = status_tx.send(DeviceLinkStatus::Disconnected);
                    break;
                }
                _ => {}
            }
        }
    })
}

pub(crate) async fn send_register_request(
    shared_client: SharedHttpClient,
    service_id: &ServiceId,
    data: Vec<u8>,
) -> Result<(), ProtocolImplError> {
    let register_uri = format!("{UP_REGISTER_PATH}/{}", hex::encode(service_id.to_bytes()));
    let request = HttpRequest {
        method: Method::Post,
        uri: register_uri,
        headers: Headers::new(),
        body: Some(Content::Bytes(data)),
    };

    let (response_tx, mut response_rx) = mpsc::channel(1);

    {
        let mut client = shared_client.lock().await;
        let stream_id = client
            .client
            .request(request)
            .await
            .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))?;

        if let Some(response) = client.buffered_responses.remove(&stream_id) {
            let _ = response_tx.send(response).await;
        } else {
            let _ = client.response_senders.insert(stream_id, response_tx);
        }
    };

    match response_rx.recv().await {
        Some(response) => {
            if response.status == 200 {
                debug!("Registration successful for service_id: {service_id:?}");
                Ok(())
            } else {
                warn!("Registration failed with status: {}", response.status);
                Err(ProtocolImplError::Http3Error(format!(
                    "Registration failed with status: {}",
                    response.status
                )))
            }
        }
        None => {
            Err(ProtocolImplError::Http3Error("Connection closed during registration".to_string()))
        }
    }
}

pub(crate) async fn client_side_pin_code_generation(
    shared_client: &SharedHttpClient,
    pin_event_rx: Arc<AsyncMutex<mpsc::Receiver<PinComparisonEvent>>>,
    tls_binder: Vec<u8>,
) -> Result<String, ProtocolImplError> {
    info!("client_side_pin_code_generation start pin comparison handshake");
    // --- Initiate Manual PIN Comparison Handshake ---
    let client_nonce = generate_nonce();

    {
        let msg = messages::serialize_initiate_pin_compare();
        let client_lock = shared_client.lock().await;
        client_lock
            .client
            .send_control_message(&msg)
            .await
            .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))?;
    }

    info!("client_side_pin_code_generation wait for commitment");
    // Wait for PinCompareCommitment
    let server_nonce_commitment = {
        let mut pin_rx = pin_event_rx.lock().await;
        let commitment_result =
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    match pin_rx.recv().await {
                        Some(PinComparisonEvent::PinCompareCommitment { server_nonce_commitment }) => {
                            break Ok(server_nonce_commitment);
                        }
                        Some(other_event) => {
                            log::info!("Ignoring unexpected event while waiting for PinCompareCommitment: {other_event:?}");
                        }
                        None => {
                            break Err(ProtocolImplError::IoError(
                                "Control channel closed during pin comparison".into(),
                            ));
                        }
                    }
                }
            })
            .await;

        match commitment_result {
            Ok(Ok(commitment)) => commitment,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                return Err(ProtocolImplError::IoError(
                    "Timeout waiting for PinCompareCommitment".into(),
                ));
            }
        }
    };

    info!("client_side_pin_code_generation send continue");
    // Send ContinuePinCompare
    {
        let msg = messages::serialize_continue_pin_compare(&client_nonce);
        let client_lock = shared_client.lock().await;
        client_lock
            .client
            .send_control_message(&msg)
            .await
            .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))?;
    }

    info!("client_side_pin_code_generation wait for response");
    // Wait for PinCompareResponse
    let server_nonce = {
        let mut pin_rx = pin_event_rx.lock().await;
        let response_result =
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    match pin_rx.recv().await {
                        Some(PinComparisonEvent::PinCompareResponse { server_nonce }) => {
                            break Ok(server_nonce);
                        }
                        Some(other_event) => {
                            log::info!("Ignoring unexpected event while waiting for PinCompareResponse: {other_event:?}");
                        }
                        None => {
                            break Err(ProtocolImplError::IoError(
                                "Control channel closed during pin comparison".into(),
                            ));
                        }
                    }
                }
            })
            .await;

        match response_result {
            Ok(Ok(nonce)) => nonce,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                return Err(ProtocolImplError::IoError(
                    "Timeout waiting for PinCompareResponse".into(),
                ));
            }
        }
    };

    // TODO: consider if crypto_provider_rustcrypto::RustCrypto should be configurable via the
    // `UpCommunicationProtocolImpl` struct to support other providers in the future.
    // Verify commitment
    let expected_commitment =
        calculate_commitment::<crypto_provider_rustcrypto::RustCrypto>(&tls_binder, &server_nonce);
    if server_nonce_commitment != expected_commitment {
        return Err(ProtocolImplError::IoError("Server nonce commitment mismatch".to_string()));
    }

    // Derive PIN
    let pin_code = derive_pin::<crypto_provider_rustcrypto::RustCrypto>(
        &tls_binder,
        &client_nonce,
        &server_nonce,
    );

    info!("client_side_pin_code_generation generate pin code {pin_code:?}");
    Ok(pin_code)
}

pub(crate) async fn server_side_pin_code_generation(
    server: Arc<dyn Http3Server>,
    peer_info: PeerInfo,
    pin_event_rx: Arc<AsyncMutex<mpsc::Receiver<PinComparisonEvent>>>,
    tls_binder: Vec<u8>,
) -> Result<String, ProtocolImplError> {
    info!("server_side_pin_code_generation send pin comparison commitment");
    let server_nonce = generate_nonce();
    let commitment =
        calculate_commitment::<crypto_provider_rustcrypto::RustCrypto>(&tls_binder, &server_nonce);

    {
        let msg = messages::serialize_pin_compare_commitment(&commitment);
        server
            .send_control_message(peer_info.clone(), &msg)
            .await
            .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))?;
    }

    info!("server_side_pin_code_generation wait for pin comparison continue");
    let client_nonce = {
        let mut pin_rx = pin_event_rx.lock().await;
        let continue_result =
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                loop {
                    match pin_rx.recv().await {
                        Some(PinComparisonEvent::ContinuePinCompare { client_nonce }) => {
                            break Ok(client_nonce);
                        }
                        Some(other_event) => {
                            log::info!("Ignoring unexpected event while waiting for ContinuePinCompare: {other_event:?}");
                        }
                        None => {
                            break Err(ProtocolImplError::IoError(
                                "Control channel closed during pin comparison".into(),
                            ));
                        }
                    }
                }
            })
            .await;

        match continue_result {
            Ok(Ok(nonce)) => nonce,
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                return Err(ProtocolImplError::IoError(
                    "Timeout waiting for ContinuePinCompare".into(),
                ));
            }
        }
    };

    info!("server_side_pin_code_generation send pin comparison response");
    {
        let msg = messages::serialize_pin_compare_response(&server_nonce);
        server
            .send_control_message(peer_info, &msg)
            .await
            .map_err(|e| ProtocolImplError::Http3Error(e.to_string()))?;
    }

    let pin_code = derive_pin::<crypto_provider_rustcrypto::RustCrypto>(
        &tls_binder,
        &client_nonce,
        &server_nonce,
    );

    info!("server_side_pin_code_generation generate pin {pin_code:?}");
    Ok(pin_code)
}

const NONCE_LEN: usize = 16;
const COMMITMENT_LEN: usize = 32;
const PIN_BYTES_LEN: usize = 3;

pub(crate) fn generate_nonce() -> Vec<u8> {
    let mut nonce = vec![0u8; NONCE_LEN];
    thread_rng().fill(&mut nonce[..]);
    nonce
}

pub(crate) fn calculate_commitment<C: CryptoProvider>(
    tls_binder: &[u8],
    server_nonce: &[u8],
) -> Vec<u8> {
    let hkdf = C::HkdfSha256::new(Some(tls_binder), server_nonce);
    let mut commitment = vec![0u8; COMMITMENT_LEN];
    let _ = hkdf.expand(b"DDP_DerivePinCommitment", &mut commitment);
    commitment
}

pub(crate) fn derive_pin<C: CryptoProvider>(
    tls_binder: &[u8],
    client_nonce: &[u8],
    server_nonce: &[u8],
) -> String {
    let mut ikm = Vec::with_capacity(client_nonce.len() + server_nonce.len());
    ikm.extend_from_slice(client_nonce);
    ikm.extend_from_slice(server_nonce);
    let hkdf = C::HkdfSha256::new(Some(tls_binder), &ikm);
    let mut pin_bytes = [0u8; PIN_BYTES_LEN];
    let _ = hkdf.expand(b"DDP_DerivePin", &mut pin_bytes);

    // Convert 3 bytes to an integer and modulo 10^6
    let pin_int = u32::from_be_bytes([0, pin_bytes[0], pin_bytes[1], pin_bytes[2]]);
    let pin_code = pin_int % 1_000_000;

    format!("{pin_code:06}")
}
