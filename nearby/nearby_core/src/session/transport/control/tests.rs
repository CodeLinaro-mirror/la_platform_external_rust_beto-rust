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

use super::*;
use crate::session::data_link::{
    AdhocWifiCapabilities, AdhocWifiCredentials, AdhocWifiNegotiationResult, GroupOwnerPreference,
    WifiDirectCapabilities,
};
use crate::session::transport::TransportReadiness;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn test_two_step_wifi_migration() {
    let (init_tx, resp_rx) = mpsc::channel(64);
    let (resp_tx, init_rx) = mpsc::channel(64);

    let initiator_cc = ControlChannel::new(init_tx, init_rx);
    let responder_cc = ControlChannel::new(resp_tx, resp_rx);

    let (_status_tx, status_rx) = watch::channel(TransportReadiness::Ready);
    let initiator = ControlChannelMigrationInitiator::new(initiator_cc, status_rx.clone());
    let mut responder = ControlChannelMigrationResponder::new(responder_cc, status_rx);

    let mut event_rx = responder.migration_event_receiver().unwrap();

    let cancellation_token = CancellationToken::new();
    let nonce = 42;

    let initiator_task = tokio::spawn({
        let initiator = initiator.clone();
        let cancellation_token = cancellation_token.clone();
        async move {
            let caps = AdhocWifiCapabilities {
                wifi_direct_capabilities: Some(WifiDirectCapabilities {
                    usable_frequencies: vec![2412],
                    group_owner_preference: GroupOwnerPreference::Preferred,
                    connected_ap_frequency: None,
                }),
                wifi_aware_capabilities: None,
            };
            initiator.request_adhoc_wifi(caps, nonce, true, cancellation_token).await
        }
    });

    // 1. Responder receives AdhocWifiRequested event
    let event = event_rx.recv().await.unwrap();
    let (server_tx, server_rx) = oneshot::channel();
    if let crate::session::data_link::MigrationResponderEvent::AdhocWifiRequested {
        nonce: received_nonce,
        ..
    } = event
    {
        assert_eq!(received_nonce, nonce);

        // 2. Responder accepts the request
        responder
            .respond_to_adhoc_wifi(AdhocWifiNegotiationResult::Accept {
                credentials: AdhocWifiCredentials::WifiDirect {
                    ssid: "test_ssid".to_string(),
                    password: "test_password".to_string(),
                    frequency: 2412,
                },
                initiator_as_host: false,
                server_info_receiver: server_rx,
            })
            .await
            .unwrap();
    } else {
        panic!("Expected AdhocWifiRequested event");
    }

    // 3. Initiator's request_adhoc_wifi finishes and returns AdhocWifiNegotiationResult
    let initiator_result = initiator_task.await.unwrap().unwrap();
    if let AdhocWifiNegotiationResult::Accept { server_info_receiver, .. } = initiator_result {
        // 4. Simulate responder's adhoc server getting hosted and sending its SocketAddr
        let expected_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 8080);
        server_tx.send(expected_addr).unwrap();

        // 5. Wait for the initiator to receive the SocketAddr
        let received_addr = tokio::time::timeout(Duration::from_secs(2), server_info_receiver)
            .await
            .expect("Timeout waiting for server info")
            .unwrap();

        assert_eq!(received_addr, expected_addr);
    } else {
        panic!("Expected AdhocWifiNegotiationResult::Accept");
    }
}
