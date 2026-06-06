// Copyright 2025 Google LLC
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

use crate::connection::endpoint::{
    AuthenticatedEndpointChannel, AuthenticatedRelationship, AuthenticationChannelResult,
    ChannelCloseSource, ConnectionStatusChange, ConnectionStatusNotifier, IncomingChannelInfo,
    InitialChannelResult, MockEndpointChannelManager, UnconfirmedRelationship,
};
use crate::connection::manager::ConnectionManagerImpl;
use crate::connection::tests::fakes::{
    FakeAuthenticatedEndpointChannel, FakeConnectingOrQueuedEndpointChannel,
    FakeIncomingPayloadTracker, FakeUnconfirmedEndpointChannel,
};
use crate::connection::ConnectionManager;
use crate::discovery::DeviceUniqueId;
use crate::{
    ConnectionConstraints, ConnectionEvent, ConnectionRequest, DeviceInfo, DeviceType,
    DiscoveryProtocol, IncomingPayloadType, IncomingTransferState, NearbyDevice,
    OutgoingTransferState, Payload, PayloadContent, PayloadId, ServiceId, VisibilityScope,
};
use identity_manager::types::StableDeviceId;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::sleep;

struct TestHarness {
    mock_endpoint_channel_manager: MockEndpointChannelManager,
    channel: FakeConnectingOrQueuedEndpointChannel,
}
fn setup(queued: bool) -> TestHarness {
    let _ = env_logger::builder().is_test(true).try_init();
    // Create a mock EndpointChannelManager
    let mut mock_endpoint_channel_manager = MockEndpointChannelManager::new();
    let fake_channel = FakeConnectingOrQueuedEndpointChannel::new(queued);
    let fake_channel_clone = fake_channel.clone();
    // Configure the mock get_or_create_connection method
    mock_endpoint_channel_manager.expect_create_outgoing_connection().times(1).return_once(
        move |_, _| {
            let (tx, rx) = oneshot::channel();
            let (status_tx, status_rx) = mpsc::channel(1);
            tokio::spawn(async move {
                if let Ok(source) = rx.await {
                    let _ = status_tx.send(ConnectionStatusChange::Closed(source)).await;
                }
            });
            Ok((InitialChannelResult::ConnectingOrQueued(Box::new(fake_channel_clone)), status_rx))
        },
    );
    mock_endpoint_channel_manager.expect_virtual_connections().times(1).returning(|| {
        let (_tx, rx) = mpsc::channel(1);
        Ok(rx)
    });
    TestHarness { mock_endpoint_channel_manager, channel: fake_channel }
}

fn setup_authenticated() -> (ConnectionManagerImpl, FakeAuthenticatedEndpointChannel) {
    let _ = env_logger::builder().is_test(true).try_init();
    let mut mock_endpoint_channel_manager = MockEndpointChannelManager::new();

    let authenticated_channel = authenticated_channel();
    let authenticated_channel_clone = authenticated_channel.clone();

    mock_endpoint_channel_manager.expect_create_outgoing_connection().times(1).return_once(
        move |_, _| {
            let (tx, rx) = oneshot::channel();
            let (status_tx, status_rx) = mpsc::channel(1);
            tokio::spawn(async move {
                if let Ok(source) = rx.await {
                    let _ = status_tx.send(ConnectionStatusChange::Closed(source)).await;
                }
            });
            Ok((
                InitialChannelResult::AuthenticationResult(
                    AuthenticationChannelResult::Authenticated(Box::new(
                        authenticated_channel_clone,
                    )),
                ),
                status_rx,
            ))
        },
    );
    mock_endpoint_channel_manager.expect_virtual_connections().times(1).returning(|| {
        let (_tx, rx) = mpsc::channel(1);
        Ok(rx)
    });

    let connection_manager = ConnectionManagerImpl::new(Box::new(mock_endpoint_channel_manager));
    (connection_manager, authenticated_channel)
}

fn nearby_device() -> NearbyDevice {
    NearbyDevice::new(
        123,
        DeviceInfo::Presence {
            name: "device".to_string(),
            is_name_truncated: false,
            image_url: None,
            device_type: DeviceType::Unknown,
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Everyone,
        },
    )
}

fn unconfirmed_channel() -> FakeUnconfirmedEndpointChannel {
    let device = nearby_device();
    let shared_secret = vec![1, 2];
    let pin_code = "0123".to_string();
    let unconfirmed_relationship = UnconfirmedRelationship::Public;
    let handshake_data = vec![5, 6];
    FakeUnconfirmedEndpointChannel::new(
        Some(device.device_info.clone()),
        shared_secret,
        pin_code,
        unconfirmed_relationship,
        Some(handshake_data),
    )
}

fn authenticated_channel() -> FakeAuthenticatedEndpointChannel {
    let device = nearby_device();
    let shared_secret = vec![1, 2, 3];
    let relationship = AuthenticatedRelationship::Private;
    let provider = Some("test_provider".to_string());
    let handshake_data = vec![4, 5, 6];
    FakeAuthenticatedEndpointChannel::new(
        Some(device.device_info.clone()),
        shared_secret,
        relationship,
        provider,
        Some(handshake_data),
    )
}

#[tokio::test(start_paused = true)]
async fn test_initiate_outgoing_connecting_then_accepted_then_ready_channel_closed() {
    let harness = setup(false);

    // Create a ConnectionManagerImpl with the mock manager
    let connection_manager =
        ConnectionManagerImpl::new(Box::new(harness.mock_endpoint_channel_manager));

    // Call initiate_outgoing_connection
    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(
                ConnectionConstraints::HighBandwidth {
                    ip_network: false,
                    mobility: false,
                    topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
                },
                None,
                None,
            ),
        )
        .await
        .unwrap();

    let unconfirmed_channel = unconfirmed_channel();
    harness
        .channel
        .set_result(Ok(AuthenticationChannelResult::Unconfirmed(Box::new(
            unconfirmed_channel.clone(),
        ))))
        .await;

    sleep(Duration::from_millis(100)).await;

    let event = handle.event().await.unwrap();
    let pin_code_validator = match event {
        ConnectionEvent::ConnectionInit { auth_result, .. } => match auth_result {
            crate::AuthenticationResult::Public { pin_code_validator } => pin_code_validator,
            _ => panic!("Unexpected auth result"),
        },
        _ => panic!("Unexpected event"),
    };

    pin_code_validator.accept();

    sleep(Duration::from_millis(100)).await;

    let event = handle.event().await.unwrap();

    assert!(matches!(event, ConnectionEvent::Connected));

    let ready_channel = unconfirmed_channel.ready_channel();

    assert!(unconfirmed_channel.is_accepted());

    handle.close(Some(vec![1, 2])).await;

    sleep(Duration::from_millis(100)).await;

    assert_eq!(
        ready_channel.channel_close_source(),
        Some(ChannelCloseSource::Remote { reason: Some(vec![1, 2]) })
    );
}

#[tokio::test(start_paused = true)]
async fn test_initiate_outgoing_connection_queued_cancelled() {
    let harness = setup(true);

    // Create a ConnectionManagerImpl with the mock manager
    let connection_manager =
        ConnectionManagerImpl::new(Box::new(harness.mock_endpoint_channel_manager));

    // Call initiate_outgoing_connection
    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(
                ConnectionConstraints::HighBandwidth {
                    ip_network: false,
                    mobility: false,
                    topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
                },
                None,
                None,
            ),
        )
        .await
        .unwrap();

    // Assert that queued event is received.

    let first_event = handle.event().await.unwrap();

    assert!(matches!(first_event, ConnectionEvent::Queued));

    // Give the spawned wait_until_connected task a chance to run.
    sleep(Duration::from_millis(100)).await;

    handle.close(None).await;

    harness.channel.wait_for_cancellation().await;

    let unconfirmed_channel = unconfirmed_channel();
    harness
        .channel
        .set_result(Ok(AuthenticationChannelResult::Unconfirmed(Box::new(
            unconfirmed_channel.clone(),
        ))))
        .await;

    sleep(Duration::from_millis(100)).await;

    // Verify that if the connection returns after cancellation, it's correctly rejected.
    assert!(unconfirmed_channel.is_rejected());
}

#[tokio::test(start_paused = true)]
async fn test_initiate_outgoing_connection_already_exists() {
    let harness = setup(false);
    let connection_manager =
        ConnectionManagerImpl::new(Box::new(harness.mock_endpoint_channel_manager));

    let device_id = DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes()));
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };
    let request = ConnectionRequest::new(
        ConnectionConstraints::HighBandwidth {
            ip_network: false,
            mobility: false,
            topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
        },
        None,
        None,
    );

    // First call should succeed.
    let _handle = connection_manager
        .initiate_outgoing_connection(device_id.clone(), protocol.clone(), None, request.clone())
        .await
        .unwrap();

    // Second call should fail.
    let result = connection_manager
        .initiate_outgoing_connection(device_id, protocol.clone(), None, request)
        .await;

    assert!(matches!(
        result,
        Err(crate::connection::ConnectionError::ConnectionExists { protocol: p }) if p == protocol
    ));
}

#[tokio::test(start_paused = true)]
async fn test_unconfirmed_connection_accepted() {
    let _ = env_logger::builder().is_test(true).try_init();
    let mut mock_endpoint_channel_manager = MockEndpointChannelManager::new();

    let device = nearby_device();
    let shared_secret = vec![1, 2, 3];
    let pin_code = "1234".to_string();
    let handshake_data = vec![4, 5, 6];

    let unconfirmed_channel = FakeUnconfirmedEndpointChannel::new(
        Some(device.device_info.clone()),
        shared_secret.clone(),
        pin_code.clone(),
        UnconfirmedRelationship::Public,
        Some(handshake_data.clone()),
    );
    let unconfirmed_channel_clone = unconfirmed_channel.clone();

    mock_endpoint_channel_manager.expect_create_outgoing_connection().times(1).return_once(
        move |_, _| {
            let (tx, rx) = oneshot::channel();
            let (status_tx, status_rx) = mpsc::channel(1);
            tokio::spawn(async move {
                if let Ok(source) = rx.await {
                    let _ = status_tx.send(ConnectionStatusChange::Closed(source)).await;
                }
            });
            Ok((
                InitialChannelResult::AuthenticationResult(
                    AuthenticationChannelResult::Unconfirmed(Box::new(unconfirmed_channel_clone)),
                ),
                status_rx,
            ))
        },
    );
    mock_endpoint_channel_manager.expect_virtual_connections().times(1).returning(|| {
        let (_tx, rx) = mpsc::channel(1);
        Ok(rx)
    });

    let connection_manager = ConnectionManagerImpl::new(Box::new(mock_endpoint_channel_manager));

    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(ConnectionConstraints::LowBandwidth, None, None),
        )
        .await
        .unwrap();

    let event = handle.event().await.unwrap();
    let pin_code_validator = match event {
        ConnectionEvent::ConnectionInit {
            device_info,
            auth_result,
            provider,
            handshake_data: received_handshake_data,
        } => {
            assert_eq!(device_info.unwrap(), device.device_info().clone());
            assert!(provider.is_none());
            assert_eq!(received_handshake_data, Some(handshake_data));
            match auth_result {
                crate::AuthenticationResult::Public { pin_code_validator } => {
                    assert_eq!(pin_code_validator.pin_code(), pin_code);
                    pin_code_validator
                }
                _ => panic!("Unexpected auth result"),
            }
        }
        _ => panic!("Unexpected event"),
    };

    pin_code_validator.accept();

    // Give time for accept to be processed.
    sleep(Duration::from_millis(100)).await;

    assert!(unconfirmed_channel.is_accepted());
}

#[tokio::test(start_paused = true)]
async fn test_authenticated_connection_auto_accepted() {
    let (connection_manager, authenticated_channel) = setup_authenticated();

    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(ConnectionConstraints::LowBandwidth, None, None),
        )
        .await
        .unwrap();

    let event = handle.event().await.unwrap();
    match event {
        ConnectionEvent::ConnectionInit { device_info, auth_result, provider, handshake_data } => {
            assert_eq!(device_info, *authenticated_channel.device_info());
            assert_eq!(provider, authenticated_channel.provider());
            assert_eq!(handshake_data, authenticated_channel.handshake_data());
            assert!(matches!(auth_result, crate::AuthenticationResult::Private));
        }
        _ => panic!("Unexpected event"),
    };

    // Give time for the auto-accept to be processed.
    sleep(Duration::from_millis(100)).await;

    // This will panic if accept() was not called on the authenticated_channel
    let _ready_channel = authenticated_channel.ready_channel();
}

#[tokio::test(start_paused = true)]

async fn test_send_payload_and_get_transfer_updates() {
    let (connection_manager, authenticated_channel) = setup_authenticated();
    // Call initiate_outgoing_connection
    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(
                ConnectionConstraints::HighBandwidth {
                    ip_network: false,
                    mobility: false,
                    topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
                },
                None,
                None,
            ),
        )
        .await
        .unwrap();

    // Connection init event
    let _ = handle.event().await.unwrap();

    // Connected event
    let _ = handle.event().await.unwrap();

    sleep(Duration::from_millis(100)).await;

    let ready_channel = authenticated_channel.ready_channel();

    // Now the connection is ready. Let's send a payload.
    let payload_id = PayloadId(12345);
    let payload = Payload::new(payload_id, PayloadContent::Bytes(vec![1, 2, 3, 4]), false);
    handle.send(payload).unwrap();

    // Get the tracker from the fake ready channel to simulate state changes.
    let tracker = ready_channel.outgoing_payload_tracker();

    // Check for Queued state
    let event = handle.event().await.unwrap();

    match event {
        ConnectionEvent::OutgoingTransfer { payload_id: pid, state } => {
            assert_eq!(pid, payload_id);
            assert_eq!(state, OutgoingTransferState::Queued);
        }
        _ => panic!("Unexpected event"),
    }

    // Change state to Transferring
    tracker.change_state(OutgoingTransferState::Transferring { bytes_sent: 100 });

    sleep(Duration::from_millis(100)).await;

    let event = handle.event().await.unwrap();

    match event {
        ConnectionEvent::OutgoingTransfer { payload_id: pid, state } => {
            assert_eq!(pid, payload_id);

            assert_eq!(state, OutgoingTransferState::Transferring { bytes_sent: 100 });
        }

        _ => panic!("Unexpected event"),
    }

    // Change state to TransferComplete

    tracker.change_state(OutgoingTransferState::TransferComplete);

    sleep(Duration::from_millis(100)).await;

    let event = handle.event().await.unwrap();

    match event {
        ConnectionEvent::OutgoingTransfer { payload_id: pid, state } => {
            assert_eq!(pid, payload_id);

            assert_eq!(state, OutgoingTransferState::TransferComplete);
        }

        _ => panic!("Unexpected event"),
    }
}

#[tokio::test(start_paused = true)]
async fn test_receive_payload_and_get_transfer_updates() {
    let (connection_manager, authenticated_channel) = setup_authenticated();
    // Call initiate_outgoing_connection
    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(
                ConnectionConstraints::HighBandwidth {
                    ip_network: false,
                    mobility: false,
                    topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
                },
                None,
                None,
            ),
        )
        .await
        .unwrap();

    // Connection init event
    let _ = handle.event().await.unwrap();

    // Connected event
    let _ = handle.event().await.unwrap();

    sleep(Duration::from_millis(100)).await;

    let ready_channel = authenticated_channel.ready_channel();

    // Now the connection is ready. Let's push an incoming payload.
    let payload_id = PayloadId(54321);
    let incoming_payload_type = IncomingPayloadType::Bytes { total_bytes: 4 };
    let tracker = FakeIncomingPayloadTracker::new(payload_id, incoming_payload_type.clone());

    ready_channel.push_incoming_payload_tracker(Box::new(tracker.clone())).await;

    // Check for Transferring state
    let event = handle.event().await.unwrap();
    match event {
        ConnectionEvent::IncomingTransfer {
            payload_id: pid,
            incoming_payload_type: p_type,
            state,
        } => {
            assert_eq!(pid, payload_id);
            assert_eq!(p_type, incoming_payload_type);
            assert_eq!(state, IncomingTransferState::Transferring { bytes_received: 0 });
        }
        _ => panic!("Unexpected event"),
    }

    // Change state to Transferring with more bytes
    tracker.change_state(IncomingTransferState::Transferring { bytes_received: 100 });
    sleep(Duration::from_millis(100)).await;
    let event = handle.event().await.unwrap();
    match event {
        ConnectionEvent::IncomingTransfer { payload_id: pid, state, .. } => {
            assert_eq!(pid, payload_id);
            assert_eq!(state, IncomingTransferState::Transferring { bytes_received: 100 });
        }
        _ => panic!("Unexpected event"),
    }

    // Change state to PayloadReceived
    let received_payload = Payload::new(payload_id, PayloadContent::Bytes(vec![1, 2, 3, 4]), false);
    tracker
        .change_state(IncomingTransferState::PayloadReceived { payload: received_payload.clone() });
    sleep(Duration::from_millis(100)).await;
    let event = handle.event().await.unwrap();
    match event {
        ConnectionEvent::IncomingTransfer { payload_id: pid, state, .. } => {
            assert_eq!(pid, payload_id);
            assert_eq!(state, IncomingTransferState::PayloadReceived { payload: received_payload });
        }
        _ => panic!("Unexpected event"),
    }
}

fn setup_virtual() -> (ConnectionManagerImpl, mpsc::Sender<IncomingChannelInfo>) {
    let _ = env_logger::builder().is_test(true).try_init();
    let mut mock_endpoint_channel_manager = MockEndpointChannelManager::new();

    let (tx, rx) = mpsc::channel(1);

    mock_endpoint_channel_manager.expect_virtual_connections().times(1).return_once(move || Ok(rx));

    let connection_manager = ConnectionManagerImpl::new(Box::new(mock_endpoint_channel_manager));
    (connection_manager, tx)
}

#[tokio::test(start_paused = true)]
async fn test_virtual_incoming_connection() {
    let (connection_manager, tx) = setup_virtual();

    // Prepare the incoming channel info to be sent
    let authenticated_channel = authenticated_channel();
    let (_close_tx, close_rx) = oneshot::channel();
    let (status_tx, status_rx) = mpsc::channel(1);
    tokio::spawn(async move {
        if let Ok(source) = close_rx.await {
            let _ = status_tx.send(ConnectionStatusChange::Closed(source)).await;
        }
    });
    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new(789u128.to_be_bytes()));
    let discovery_protocol = DiscoveryProtocol::Presence { service_id: ServiceId::from(1) };

    let incoming_channel_info = IncomingChannelInfo {
        device_unique_id: device_unique_id.clone(),
        discovery_protocol: discovery_protocol.clone(),
        endpoint_channel: AuthenticationChannelResult::Authenticated(Box::new(
            authenticated_channel.clone(),
        )),
        connection_status_notifier: status_rx,
    };

    // Send the incoming channel info to the connection manager
    tx.send(incoming_channel_info).await.unwrap();

    // Call virtual_incoming_connection and expect to receive the handle
    let (protocol, handle) = connection_manager.virtual_incoming_connection().await.unwrap();

    // Assertions
    assert_eq!(protocol, discovery_protocol);

    let event = handle.event().await.unwrap();
    match event {
        ConnectionEvent::ConnectionInit { device_info, auth_result, provider, handshake_data } => {
            assert_eq!(device_info, *authenticated_channel.device_info());
            assert_eq!(provider, authenticated_channel.provider());
            assert_eq!(handshake_data, authenticated_channel.handshake_data());
            assert!(matches!(auth_result, crate::AuthenticationResult::Private));
        }
        _ => panic!("Unexpected event"),
    };

    sleep(Duration::from_millis(100)).await;

    let _ready_channel = authenticated_channel.ready_channel();
}

#[tokio::test(start_paused = true)]
async fn test_connection_handle_clonable_and_closable() {
    let (connection_manager, authenticated_channel) = setup_authenticated();

    let handle = connection_manager
        .initiate_outgoing_connection(
            DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            None,
            ConnectionRequest::new(ConnectionConstraints::LowBandwidth, None, None),
        )
        .await
        .unwrap();

    // Clone the handle
    let handle_clone = handle.clone();

    // Start a task to wait for an event
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        // First event is ConnectionInit
        let _ = handle.event().await;
        // Second event is Connected
        let _ = handle.event().await;
        // Third event is None when closed
        let event = handle.event().await;
        let _ = tx.send(event);
    });

    // Give the task a chance to start and wait on the lock/receiver
    sleep(Duration::from_millis(50)).await;

    // Close the connection using the clone
    handle_clone.close(None).await;

    // The event loop should terminate and the receiver should return None
    let event = rx.await.unwrap();
    assert!(event.is_none());

    // Verify the channel is closed
    let ready_channel = authenticated_channel.ready_channel();
    assert_eq!(
        ready_channel.channel_close_source(),
        Some(ChannelCloseSource::Remote { reason: None })
    );
}
