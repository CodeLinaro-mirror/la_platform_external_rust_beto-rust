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

use crate::connection::endpoint::protocol::{
    AdhocWifiMigrationInitiator, AdhocWifiMigrationResponder, BwmNegotiationEvent,
    ClientConnectionMethod, DeviceLinkStatus, ProtocolImplError, SignalingChannel,
    UpgradeCapability, UpgradeCredentials, UpgradeResponse,
};
use crate::connection::ConnectionError;
use crate::{AlreadySubscribed, ConnectionConstraints, DiscoveryProtocol};
use async_trait::async_trait;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch};
use tokio::time::{timeout, Duration};

struct TestSignalingChannel {
    #[allow(dead_code)]
    event_tx: mpsc::Sender<BwmNegotiationEvent>,
    event_rx: AsyncMutex<Option<mpsc::Receiver<BwmNegotiationEvent>>>,
    request_tx: mpsc::Sender<(UpgradeCapability, i64)>,
    response_tx: mpsc::Sender<UpgradeResponse>,
    joined_tx: mpsc::Sender<SocketAddr>,
}

type TestSignalingChannelWithReceivers = (
    TestSignalingChannel,
    mpsc::Receiver<(UpgradeCapability, i64)>,
    mpsc::Receiver<UpgradeResponse>,
    mpsc::Receiver<SocketAddr>,
);

impl TestSignalingChannel {
    fn new() -> TestSignalingChannelWithReceivers {
        let (event_tx, event_rx) = mpsc::channel(10);
        let (request_tx, request_rx) = mpsc::channel(10);
        let (response_tx, response_rx) = mpsc::channel(10);
        let (joined_tx, joined_rx) = mpsc::channel(10);
        (
            Self {
                event_tx,
                event_rx: AsyncMutex::new(Some(event_rx)),
                request_tx,
                response_tx,
                joined_tx,
            },
            request_rx,
            response_rx,
            joined_rx,
        )
    }
}

#[async_trait]
impl SignalingChannel for TestSignalingChannel {
    async fn send_upgrade_request(
        &self,
        capability: UpgradeCapability,
        nonce: i64,
    ) -> Result<(), ConnectionError> {
        let _ = self.request_tx.send((capability, nonce)).await;
        Ok(())
    }

    async fn send_upgrade_response(
        &self,
        response: UpgradeResponse,
    ) -> Result<(), ConnectionError> {
        let _ = self.response_tx.send(response).await;
        Ok(())
    }

    async fn send_medium_joined(&self, socket_addr: SocketAddr) -> Result<(), ConnectionError> {
        let _ = self.joined_tx.send(socket_addr).await;
        Ok(())
    }

    fn event_receiver(&self) -> Result<mpsc::Receiver<BwmNegotiationEvent>, AlreadySubscribed> {
        let mut lock = self.event_rx.try_lock().map_err(|_| AlreadySubscribed {})?;
        lock.take().ok_or(AlreadySubscribed {})
    }

    async fn disconnect(&self) -> Result<(), ConnectionError> {
        Ok(())
    }

    async fn reconnect(&self, _method: ClientConnectionMethod) -> Result<(), ProtocolImplError> {
        Ok(())
    }

    async fn request_connection_constraints_change(
        &mut self,
        _protocol: DiscoveryProtocol,
        _constraints: ConnectionConstraints,
    ) -> Result<(), ProtocolImplError> {
        Ok(())
    }

    fn status(&self) -> watch::Receiver<DeviceLinkStatus> {
        let (_tx, rx) = watch::channel(DeviceLinkStatus::Connected);
        rx
    }
}

#[tokio::test(start_paused = true)]
async fn test_adhoc_wifi_migration_flow() {
    let (initiator_sc, mut initiator_req_rx, _initiator_resp_rx, _initiator_joined_rx) =
        TestSignalingChannel::new();
    let initiator_sc: Box<dyn SignalingChannel> = Box::new(initiator_sc);
    let initiator_sc = Arc::new(AsyncMutex::new(initiator_sc));

    let (responder_sc, _responder_req_rx, mut responder_resp_rx, mut responder_joined_rx) =
        TestSignalingChannel::new();
    let responder_sc: Box<dyn SignalingChannel> = Box::new(responder_sc);
    let responder_sc = Arc::new(AsyncMutex::new(responder_sc));

    let (initiator_event_sender, initiator_event_receiver) = mpsc::channel(10);
    let initiator =
        AdhocWifiMigrationInitiator::new(initiator_sc.clone(), initiator_event_receiver);

    let (responder_event_sender, responder_event_receiver) = mpsc::channel(10);
    let (responder, mut cap_rx) =
        AdhocWifiMigrationResponder::new(responder_sc.clone(), responder_event_receiver);

    let cap = UpgradeCapability::Supported { medium_capabilities: vec![], supports_hosting: true };
    let nonce = 12345;

    // 1. Initiator requests migration
    println!("Initiator requesting migration...");
    let initiator_task = tokio::spawn(async move { initiator.request_migration(cap, nonce).await });

    // 2. Simulate wire: take request from initiator's SC and send to responder's event receiver
    println!("Waiting for request on initiator's signaling channel...");
    let (req_cap, req_nonce) = timeout(Duration::from_secs(1), initiator_req_rx.recv())
        .await
        .expect("Timeout waiting for initiator request")
        .expect("Initiator request channel closed");

    println!("Sending request to responder's event sender...");
    responder_event_sender
        .send(BwmNegotiationEvent::UpgradeRequest { capability: req_cap.clone(), nonce: req_nonce })
        .await
        .unwrap();

    // 3. Responder receives request through the responder task
    println!("Waiting for responder to receive capability...");
    let received_cap = timeout(Duration::from_secs(1), cap_rx.recv())
        .await
        .expect("Timeout waiting for responder to receive capability")
        .expect("Responder capability channel closed");
    assert_eq!(received_cap, req_cap);

    // 4. Responder sends response
    println!("Responder sending response...");
    let response = UpgradeResponse::Host {
        credentials: UpgradeCredentials::WifiDirect {
            ssid: "test_ssid".to_string(),
            password: "test_password".to_string(),
            frequency: 2412,
        },
    };
    responder.respond_migration(response.clone()).await.unwrap();

    // 5. Simulate wire: take response from responder's SC and send to initiator's event receiver
    println!("Waiting for response on responder's signaling channel...");
    let sent_response = timeout(Duration::from_secs(1), responder_resp_rx.recv())
        .await
        .expect("Timeout waiting for responder response")
        .expect("Responder response channel closed");

    println!("Sending response to initiator's event sender...");
    initiator_event_sender
        .send(BwmNegotiationEvent::UpgradeResponse { response: sent_response.clone() })
        .await
        .unwrap();

    // 6. Initiator receives response
    println!("Waiting for initiator task to complete...");
    let (migration_result, joined_rx) = timeout(Duration::from_secs(1), initiator_task)
        .await
        .expect("Timeout waiting for initiator task")
        .unwrap()
        .expect("Initiator migration failed");
    assert!(matches!(migration_result, UpgradeResponse::Host { .. }));

    // 7. Responder sends socket addr (MediumJoined)
    println!("Responder sending socket addr...");
    let addr: SocketAddr = "192.168.49.1:12345".parse().unwrap();
    responder.send_socket_addr(addr).await.unwrap();

    // 8. Simulate wire: take MediumJoined from responder's SC and send to initiator's event receiver
    println!("Waiting for MediumJoined on responder's signaling channel...");
    let sent_addr = timeout(Duration::from_secs(1), responder_joined_rx.recv())
        .await
        .expect("Timeout waiting for responder joined event")
        .expect("Responder joined channel closed");
    assert_eq!(sent_addr, addr);

    println!("Sending MediumJoined to initiator's event sender...");
    initiator_event_sender
        .send(BwmNegotiationEvent::MediumJoined { socket_addr: sent_addr })
        .await
        .unwrap();

    // 9. Initiator receives MediumJoined
    println!("Waiting for initiator to receive joined address...");
    let joined_addr = timeout(Duration::from_secs(1), joined_rx)
        .await
        .expect("Timeout waiting for initiator to receive joined address")
        .expect("Initiator joined channel closed");
    assert_eq!(joined_addr, addr);
    println!("Test completed successfully!");
}
