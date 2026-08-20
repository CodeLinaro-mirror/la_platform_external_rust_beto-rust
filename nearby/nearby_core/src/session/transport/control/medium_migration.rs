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
//
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::session::data_link::{
    AdhocWifiCapabilities, AdhocWifiCredentials, AdhocWifiInviteResult, AdhocWifiNegotiationResult,
    LowPowerMigrationResult, MediumMigrationInitiator, MediumMigrationResponder, WifiInfraSta,
};
use crate::session::transport::control::{
    ControlChannel, ControlRequest, ControlRequestType, ControlResponse,
    MediumMigrationRequestPayload, MediumMigrationResponsePayload,
};
use crate::session::transport::TransportReadiness;
use async_trait::async_trait;
use identity_manager::types::BroadcastSessionId;
use std::io::Error;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;
use up_wire_proto::proto::ControlFrame;

#[derive(Clone)]
pub(in crate::session) struct ControlChannelMigrationInitiator {
    control_channel: Arc<ControlChannel>,
    status_receiver: watch::Receiver<TransportReadiness>,
}

impl ControlChannelMigrationInitiator {
    pub(in crate::session) fn new(
        control_channel: ControlChannel,
        status_receiver: watch::Receiver<TransportReadiness>,
    ) -> Self {
        Self { control_channel: Arc::new(control_channel), status_receiver }
    }

    async fn abort_internal(&self, nonce: i64) {
        let sequence_id = rand::random::<u64>() | 1;
        let mut abort = up_wire_proto::proto::MediumMigrationAbort::new();
        abort.set_sequence_id(nonce);

        let mut frame = ControlFrame::new();
        frame.set_sequence_id(sequence_id as i64);
        frame.set_medium_migration_abort(abort);

        let _ = self.control_channel.send_frame(frame).await;
    }

    fn spawn_server_info_listener(
        &self,
        sequence_id: i64,
        nonce: i64,
        cancellation_token: CancellationToken,
    ) -> oneshot::Receiver<SocketAddr> {
        let (server_tx, server_rx) = oneshot::channel();
        let initiator_clone = self.clone();
        let control_channel = self.control_channel.clone();

        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            let rx_server_info = control_channel.register_response_listener(sequence_id);

            let mut request_frame = ControlFrame::new();
            request_frame.set_sequence_id(sequence_id);
            request_frame
                .set_adhoc_server_info_request(up_wire_proto::proto::AdhocServerInfoRequest::new());

            if control_channel.send_frame(request_frame).await.is_err() {
                control_channel.remove_response_listener(sequence_id);
                return;
            }

            tokio::select! {
                _ = cancellation_token.cancelled() => {
                    initiator_clone.abort_internal(nonce).await;
                    control_channel.remove_response_listener(sequence_id);
                }
                res = tokio::time::timeout(Duration::from_secs(5), rx_server_info) => {
                    if let Ok(Ok(ControlResponse::MediumMigration(
                        MediumMigrationResponsePayload::AdhocServerInfo { ip_address, port },
                    ))) = res {
                        let addr = SocketAddr::new(ip_address, port);
                        let _ = server_tx.send(addr);
                    } else {
                        control_channel.remove_response_listener(sequence_id);
                    }
                }
            }
        });

        server_rx
    }
}

#[async_trait]
impl MediumMigrationInitiator for ControlChannelMigrationInitiator {
    fn status(&self) -> watch::Receiver<TransportReadiness> {
        self.status_receiver.clone()
    }

    async fn request_adhoc_wifi(
        &self,
        adhoc_wifi_capabilities: AdhocWifiCapabilities,
        nonce: i64,
        prefers_group_owner: bool,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiNegotiationResult, Error> {
        let sequence_id = nonce;

        let connected_ap_frequency = adhoc_wifi_capabilities
            .wifi_direct_capabilities
            .as_ref()
            .and_then(|caps| caps.connected_ap_frequency);

        let req = ControlRequest::MediumMigration {
            sequence_id,
            request: MediumMigrationRequestPayload::WifiDirectNegotiate {
                supported_frequencies: if let Some(caps) =
                    adhoc_wifi_capabilities.wifi_direct_capabilities
                {
                    //TODO: investigate how the usable channel list is created on Android.
                    caps.usable_frequencies
                } else {
                    Vec::new()
                },
                prefers_group_owner,
                connected_ap_frequency,
            },
        };

        let response_fut = self.control_channel.set_request_and_await_response(
            Some(sequence_id),
            req,
            Duration::from_secs(5),
        );

        let response = tokio::select! {
            _ = cancellation_token.cancelled() => {
                self.abort_internal(nonce).await;
                return Err(Error::other("Ad-hoc WFD request aborted"));
            }
            res = response_fut => {
                res.map_err(|e| Error::other(format!("Transport error: {e:?}")))?
            }
        };

        match response {
            ControlResponse::MediumMigration(MediumMigrationResponsePayload::WifiDirect {
                credentials,
                is_responder_group_owner,
            }) => {
                let server_rx =
                    self.spawn_server_info_listener(sequence_id, nonce, cancellation_token);

                Ok(AdhocWifiNegotiationResult::Accept {
                    credentials,
                    initiator_as_host: !is_responder_group_owner,
                    server_info_receiver: server_rx,
                })
            }
            ControlResponse::MediumMigration(MediumMigrationResponsePayload::NoneAvailable) => {
                Ok(AdhocWifiNegotiationResult::Reject)
            }
            _ => Err(Error::other("Invalid response frame type")),
        }
    }

    async fn invite_join_existing_network(
        &self,
        credentials: AdhocWifiCredentials,
        nonce: i64,
        cancellation_token: CancellationToken,
    ) -> Result<AdhocWifiInviteResult, Error> {
        let sequence_id = nonce;

        if !matches!(credentials, AdhocWifiCredentials::WifiDirect { .. }) {
            return Err(Error::other("Unsupported credentials type for WFD invite"));
        }

        let req = ControlRequest::MediumMigration {
            sequence_id,
            request: MediumMigrationRequestPayload::WifiDirectJoin { credentials },
        };

        let response_fut = self.control_channel.set_request_and_await_response(
            Some(sequence_id),
            req,
            Duration::from_secs(5),
        );

        let response = tokio::select! {
            _ = cancellation_token.cancelled() => {
                self.abort_internal(nonce).await;
                return Err(Error::other("WFD invite aborted"));
            }
            res = response_fut => {
                res.map_err(|e| Error::other(format!("Transport error: {e:?}")))?
            }
        };

        match response {
            ControlResponse::MediumMigration(MediumMigrationResponsePayload::WifiDirect {
                ..
            }) => {
                let server_rx =
                    self.spawn_server_info_listener(sequence_id, nonce, cancellation_token);

                Ok(AdhocWifiInviteResult::Join { server_info_receiver: server_rx })
            }
            ControlResponse::MediumMigration(MediumMigrationResponsePayload::NoneAvailable) => {
                Ok(AdhocWifiInviteResult::Reject)
            }
            _ => Err(Error::other("Invalid response frame type")),
        }
    }

    async fn request_low_power_mediums(
        &self,
        wifi_infra_sta: Option<WifiInfraSta>,
    ) -> Result<LowPowerMigrationResult, Error> {
        let sequence_id = rand::random::<i64>() | 1;

        let req = ControlRequest::MediumMigration {
            sequence_id,
            request: MediumMigrationRequestPayload::BleFallback { offered_psm: 0, wifi_infra_sta },
        };

        let res = self
            .control_channel
            .set_request_and_await_response(Some(sequence_id), req, Duration::from_secs(5))
            .await;

        let response = res.map_err(|e| Error::other(format!("Transport error: {e:?}")))?;
        match response {
            ControlResponse::MediumMigration(MediumMigrationResponsePayload::Ble {
                temp_session_id,
                ..
            }) => {
                let temp_session_id_arr: [u8; 5] = temp_session_id.try_into().map_err(|_| {
                    Error::other("Invalid temp_session_id length: expected 5 bytes")
                })?;
                let temp_session_id = BroadcastSessionId::new(temp_session_id_arr);
                Ok(LowPowerMigrationResult::TempSessionId(temp_session_id))
            }
            ControlResponse::MediumMigration(_) => {
                Err(Error::other("BLE fallback rejected by responder"))
            }
            _ => Err(Error::other("Invalid response frame type")),
        }
    }

    async fn abort(&self, nonce: i64) {
        self.abort_internal(nonce).await;
    }
}

/// Implementation of MediumMigrationResponder over a control channel.
pub(in crate::session) struct ControlChannelMigrationResponder {
    /// The underlying control channel used for receiving and replying to migration frames.
    control_channel: Arc<ControlChannel>,
    /// Receiver for monitoring transport status changes.
    status_receiver: watch::Receiver<TransportReadiness>,
    last_sequence_id: Arc<std::sync::Mutex<i64>>,
    pending_server_info_requests:
        Arc<std::sync::Mutex<std::collections::HashMap<i64, oneshot::Sender<()>>>>,
}

impl ControlChannelMigrationResponder {
    pub(in crate::session) fn new(
        control_channel: ControlChannel,
        status_receiver: watch::Receiver<TransportReadiness>,
    ) -> Self {
        Self {
            control_channel: Arc::new(control_channel),
            status_receiver,
            last_sequence_id: Arc::new(std::sync::Mutex::new(0)),
            pending_server_info_requests: Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        }
    }

    fn spawn_server_info_sender(
        &self,
        sequence_id: i64,
        server_info: oneshot::Receiver<SocketAddr>,
    ) {
        let (request_tx, request_rx) = oneshot::channel();
        {
            let mut pending =
                self.pending_server_info_requests.lock().expect("Mutex should not be poisoned");
            let _ = pending.insert(sequence_id, request_tx);
        }

        let control_channel_clone = self.control_channel.clone();
        let pending_clone = self.pending_server_info_requests.clone();
        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            let addr_res = server_info.await;
            let request_res = request_rx.await;

            if let (Ok(addr), Ok(())) = (addr_res, request_res) {
                let info_payload = MediumMigrationResponsePayload::AdhocServerInfo {
                    ip_address: addr.ip(),
                    port: addr.port(),
                };
                let mut frame = ControlFrame::from(ControlResponse::MediumMigration(info_payload));
                frame.set_sequence_id(sequence_id);
                let _ = control_channel_clone.send_frame(frame).await;
            }

            let mut pending = pending_clone.lock().expect("Mutex should not be poisoned");
            let _ = pending.remove(&sequence_id);
        });
    }
}

#[async_trait]
impl MediumMigrationResponder for ControlChannelMigrationResponder {
    fn status(&self) -> watch::Receiver<TransportReadiness> {
        self.status_receiver.clone()
    }

    async fn respond_to_adhoc_wifi(&self, result: AdhocWifiNegotiationResult) -> Result<(), Error> {
        // Safety: The last_sequence_id mutex is only locked briefly to retrieve sequence ID and is not held across panic boundaries, so it cannot be poisoned.
        let sequence_id = *self.last_sequence_id.lock().expect("Mutex should not be poisoned");

        let response = match result {
            AdhocWifiNegotiationResult::Accept {
                credentials,
                initiator_as_host,
                server_info_receiver: server_info,
            } => {
                if !matches!(credentials, AdhocWifiCredentials::WifiDirect { .. }) {
                    return Err(Error::other("Unsupported credentials type"));
                }

                let response_payload = MediumMigrationResponsePayload::WifiDirect {
                    credentials,
                    is_responder_group_owner: !initiator_as_host,
                };

                self.spawn_server_info_sender(sequence_id, server_info);

                ControlResponse::MediumMigration(response_payload)
            }
            AdhocWifiNegotiationResult::Reject => {
                ControlResponse::MediumMigration(MediumMigrationResponsePayload::NoneAvailable)
            }
        };

        let mut frame = ControlFrame::from(response);
        frame.set_sequence_id(sequence_id);

        self.control_channel.send_frame(frame).await.map_err(|e| {
            Error::other(format!("Failed to transmit WFD negotiation response: {e:?}"))
        })?;

        Ok(())
    }

    async fn respond_to_adhoc_wifi_invite(
        &self,
        result: AdhocWifiInviteResult,
    ) -> Result<(), Error> {
        // Safety: The last_sequence_id mutex is only locked briefly to retrieve sequence ID and is not held across panic boundaries, so it cannot be poisoned.
        let sequence_id = *self.last_sequence_id.lock().expect("Mutex should not be poisoned");

        let response = match result {
            AdhocWifiInviteResult::Join { server_info_receiver: server_info } => {
                let response_payload = MediumMigrationResponsePayload::WifiDirect {
                    credentials: AdhocWifiCredentials::WifiDirect {
                        ssid: String::new(),
                        password: String::new(),
                        frequency: 0,
                    },
                    is_responder_group_owner: false,
                };

                self.spawn_server_info_sender(sequence_id, server_info);

                ControlResponse::MediumMigration(response_payload)
            }
            AdhocWifiInviteResult::Reject => {
                ControlResponse::MediumMigration(MediumMigrationResponsePayload::NoneAvailable)
            }
        };

        let mut frame = ControlFrame::from(response);
        frame.set_sequence_id(sequence_id);

        self.control_channel
            .send_frame(frame)
            .await
            .map_err(|e| Error::other(format!("Failed to transmit WFD invite response: {e:?}")))?;

        Ok(())
    }

    async fn respond_to_low_power_mediums(
        &self,
        result: LowPowerMigrationResult,
    ) -> Result<(), Error> {
        // Safety: The last_sequence_id mutex is only locked briefly to retrieve sequence ID and is not held across panic boundaries, so it cannot be poisoned.
        let sequence_id = *self.last_sequence_id.lock().expect("Mutex should not be poisoned");

        let response = match result {
            LowPowerMigrationResult::TempSessionId(temp_session_id) => {
                ControlResponse::MediumMigration(MediumMigrationResponsePayload::Ble {
                    psm: 0,
                    temp_session_id: temp_session_id.as_bytes().to_vec(),
                })
            }
            LowPowerMigrationResult::Reject => {
                ControlResponse::MediumMigration(MediumMigrationResponsePayload::NoneAvailable)
            }
        };

        let mut frame = ControlFrame::from(response);
        frame.set_sequence_id(sequence_id);

        self.control_channel.send_frame(frame).await.map_err(|e| {
            Error::other(format!("Failed to transmit BLE fallback response: {e:?}"))
        })?;

        Ok(())
    }

    fn migration_event_receiver(
        &mut self,
    ) -> Result<
        mpsc::Receiver<crate::session::data_link::MigrationResponderEvent>,
        crate::AlreadySubscribed,
    > {
        let mut migration_rx =
            self.control_channel.register_request_handler(ControlRequestType::MediumMigration);
        let mut abort_rx =
            self.control_channel.register_request_handler(ControlRequestType::MediumMigrationAbort);
        let mut adhoc_server_info_rx =
            self.control_channel.register_request_handler(ControlRequestType::AdhocServerInfo);

        let (tx, event_rx) = mpsc::channel(64);
        let last_seq_id = self.last_sequence_id.clone();
        let pending_requests = self.pending_server_info_requests.clone();

        #[allow(clippy::let_underscore_future)]
        let _ = tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(ControlRequest::MediumMigration { sequence_id, request }) = migration_rx.recv() => {
                        // Safety: The last_sequence_id mutex is only locked briefly to retrieve/update sequence ID and is not held across panic boundaries, so it cannot be poisoned.
                        *last_seq_id.lock().expect("Mutex should not be poisoned") = sequence_id;

                        match request {
                            MediumMigrationRequestPayload::WifiDirectNegotiate {
                                supported_frequencies,
                                prefers_group_owner,
                                connected_ap_frequency,
                            } => {
                                let usable_frequencies = supported_frequencies;
                                let caps = AdhocWifiCapabilities {
                                    wifi_direct_capabilities: Some(crate::session::data_link::WifiDirectCapabilities {
                                        usable_frequencies,
                                        group_owner_preference: crate::session::data_link::GroupOwnerPreference::Preferred,
                                        connected_ap_frequency,
                                    }),
                                    wifi_aware_capabilities: None,
                                };
                               if tx.send(crate::session::data_link::MigrationResponderEvent::AdhocWifiRequested {
                                    adhoc_wifi_capabilities: caps,
                                    nonce: sequence_id,
                                    prefers_group_owner,
                                }).await.is_err() {
                                    break;
                                }
                            }
                            MediumMigrationRequestPayload::WifiDirectJoin { credentials } => {
                                let _ = tx.send(crate::session::data_link::MigrationResponderEvent::AdhocWifiInvited {
                                    credentials,
                                    nonce: sequence_id,
                                }).await;
                            }
                            MediumMigrationRequestPayload::BleFallback { offered_psm: _, wifi_infra_sta } => {
                                let _ = tx.send(crate::session::data_link::MigrationResponderEvent::LowPowerMediumsRequested {
                                    wifi_infra_sta,
                                }).await;
                            }
                        }
                    }
                    Some(ControlRequest::MediumMigrationAbort { sequence_id: _, abort }) = abort_rx.recv() => {
                        let _ = tx.send(crate::session::data_link::MigrationResponderEvent::Abort {
                            nonce: abort.sequence_id,
                        }).await;
                    }
                    Some(ControlRequest::AdhocServerInfo { sequence_id }) = adhoc_server_info_rx.recv() => {
                        let mut pending = pending_requests.lock().expect("Mutex should not be poisoned");
                        if let Some(tx) = pending.remove(&sequence_id) {
                            let _ = tx.send(());
                        }
                    }
                    else => break,
                }
            }
        });

        Ok(event_rx)
    }
}
