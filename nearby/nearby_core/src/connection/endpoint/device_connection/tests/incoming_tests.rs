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

use crate::connection::endpoint::adhoc_network::{AdhocNetworkManager, NetworkRequest};
use crate::connection::endpoint::device_connection::incoming::device_link::IncomingDeviceLinkImpl;
use crate::connection::endpoint::device_connection::incoming::{
    IncomingDeviceLink, IncomingDeviceLinkState,
};
use crate::connection::endpoint::protocol::{
    BwmNegotiationEvent, SignalingChannel, UpgradeCapability,
};
use crate::connection::endpoint::tests::fakes::{
    FakeCommunicationProtocolImpl, FakeServer, FakeSignalingChannel, DEVICE_CONNECTION_GLOBAL_LOCK,
};
use crate::fakes::medium::{FakeMediumManager, FakeNetwork};
use crate::medium::{ConnectionMedium, NetworkHostConfig, NetworkInfo, NetworkRole, NetworkType};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex as AsyncMutex};
use tokio_util::sync::CancellationToken;

#[tokio::test(start_paused = true)]
async fn test_incoming_device_link_migration_to_existing_network() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let medium_manager = Arc::new(FakeMediumManager::new());
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    // 1. Create an existing network in the manager
    let network_info = NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Host,
        ip_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let fake_network = Box::new(FakeNetwork::new(network_info));
    medium_manager.set_host_network_result(Ok(fake_network));

    let _existing_handle = AdhocNetworkManager::request_network(
        adhoc_network_manager.clone(),
        NetworkRequest::Host(NetworkHostConfig::WifiDirect {
            ssid: "test_ssid".to_string(),
            password: "test_password".to_string(),
            frequency: Some(2412),
        }),
        CancellationToken::new(),
    )
    .await
    .unwrap();

    let mut link = IncomingDeviceLinkImpl::new(
        medium_manager.clone(),
        adhoc_network_manager.clone(),
        migration_lock,
    );
    let mut state_rx = link.state_receiver();

    let fake_signaling_channel = FakeSignalingChannel::new();
    let event_tx = fake_signaling_channel.get_event_sender();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel)));

    FakeCommunicationProtocolImpl::reset();
    let (_, rx) = mpsc::channel(1);
    FakeCommunicationProtocolImpl::set_setup_server_result(Ok(Box::new(FakeServer::new(rx))));

    link.bind_signaling_channel(ConnectionMedium::BleL2cap, signaling_channel).await;

    // 2. Trigger migration where the other side supports hosting (so it should use our existing network)
    let capability =
        UpgradeCapability::Supported { medium_capabilities: vec![], supports_hosting: false };
    event_tx.send(BwmNegotiationEvent::UpgradeRequest { capability, nonce: 1 }).await.unwrap();

    // After migration finishes, it should be Connected to the new medium
    tokio::time::sleep(Duration::from_millis(200)).await;

    assert_eq!(
        *state_rx.borrow(),
        IncomingDeviceLinkState::Connected {
            medium: ConnectionMedium::WifiDirect { network_role: NetworkRole::Host }
        }
    );
}

#[tokio::test(start_paused = true)]
async fn test_incoming_device_link_new() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let link = IncomingDeviceLinkImpl::new(medium_manager, adhoc_network_manager, migration_lock);

    assert_eq!(*link.state_receiver().borrow(), IncomingDeviceLinkState::Inactive);
}

#[tokio::test(start_paused = true)]
async fn test_incoming_device_link_bind_signaling_channel() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link =
        IncomingDeviceLinkImpl::new(medium_manager, adhoc_network_manager, migration_lock);
    let mut state_rx = link.state_receiver();

    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new())));
    link.bind_signaling_channel(ConnectionMedium::BleL2cap, signaling_channel).await;

    assert_eq!(
        *state_rx.borrow(),
        IncomingDeviceLinkState::Connected { medium: ConnectionMedium::BleL2cap }
    );
}

#[tokio::test(start_paused = true)]
async fn test_incoming_device_link_disconnect() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link =
        IncomingDeviceLinkImpl::new(medium_manager, adhoc_network_manager, migration_lock);
    let mut state_rx = link.state_receiver();

    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new())));
    link.bind_signaling_channel(ConnectionMedium::BleL2cap, signaling_channel).await;
    assert!(matches!(*state_rx.borrow(), IncomingDeviceLinkState::Connected { .. }));

    link.disconnect().await;
    assert_eq!(*state_rx.borrow(), IncomingDeviceLinkState::Inactive);
}

#[tokio::test(start_paused = true)]
async fn test_incoming_device_link_monitor_upgrade_request() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let medium_manager = Arc::new(FakeMediumManager::new());
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        Arc::new(FakeCommunicationProtocolImpl::new()),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    let mut link =
        IncomingDeviceLinkImpl::new(medium_manager, adhoc_network_manager, migration_lock);
    let mut state_rx = link.state_receiver();

    let fake_signaling_channel = FakeSignalingChannel::new();
    let event_tx = fake_signaling_channel.get_event_sender();
    let signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>> =
        Arc::new(AsyncMutex::new(Box::new(fake_signaling_channel)));

    link.bind_signaling_channel(ConnectionMedium::BleL2cap, signaling_channel).await;

    // Send an upgrade request
    let capability =
        UpgradeCapability::Supported { medium_capabilities: vec![], supports_hosting: true };
    event_tx.send(BwmNegotiationEvent::UpgradeRequest { capability, nonce: 1 }).await.unwrap();

    // After migration fails or finishes, it should still be Connected (maybe with new medium).
    // We wait a bit for the background task to pick up the event.
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert!(matches!(*state_rx.borrow(), IncomingDeviceLinkState::Connected { .. }));
}
