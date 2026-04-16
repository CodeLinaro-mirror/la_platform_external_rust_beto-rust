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

use crate::broadcast::fast_init_scan::{FastInitScanState, MockFastInitScan};
use crate::broadcast::manager::BroadcastManagerImpl;
use crate::broadcast::{BroadcastError, BroadcastManager, MockBroadcastEngine};
use crate::connection::MockConnectionManager;
use crate::discovery::fast_init_adv::DiscoveryType;
use crate::{
    BetoCoreError, BroadcastProtocol, BroadcastRequest, ConnectionConstraints, ConnectionHandle,
    DeviceCapability, DiscoveryProtocol, NearbyActiveDiscovery, Payload, PayloadId, Proximity,
    ProximityInfo, RangingAccuracy, ServiceId, VisibilityScope,
};
use async_trait::async_trait;
use mockall::{mock, Sequence};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch::Sender;
use tokio::sync::{mpsc, watch, Mutex};

mock! {
    pub ConnectionHandle {}
    #[async_trait]
    impl ConnectionHandle for ConnectionHandle {
        fn box_clone(&self) -> Box<dyn ConnectionHandle>;
        async fn event(&self) -> Option<crate::ConnectionEvent>;
        async fn update_connection_constraints(&self, connection_constraints: ConnectionConstraints) -> Result<(), BetoCoreError>;
        fn send(&self, payload: Payload) -> Result<(), BetoCoreError>;
        fn cancel(&self, payload_id: PayloadId) -> Result<(), BetoCoreError>;
        async fn close(self: Box<Self>, reason: Option<Vec<u8>>);
    }
}

/// A test harness that holds the mock dependencies for the BroadcastManager.
struct TestHarness {
    engine: MockBroadcastEngine,
    connection_manager: MockConnectionManager,
    fast_init_scan: MockFastInitScan,
    fast_init_tx: Sender<FastInitScanState>,
    virtual_connection_sender: mpsc::Sender<(DiscoveryProtocol, Box<dyn ConnectionHandle>)>,
}

/// A helper function to set up the mock dependencies for the BroadcastManager.
fn setup() -> TestHarness {
    let _ = env_logger::builder().is_test(true).try_init();
    let mut engine = MockBroadcastEngine::new();
    let mut connection_manager = MockConnectionManager::new();
    let mut fast_init_scan = MockFastInitScan::new();

    // Set up default expectations for the background tasks that are spawned
    // when the manager is created. These prevent the tests from hanging or panicking.
    let (fast_init_tx, fast_init_rx) = watch::channel(FastInitScanState::None);
    fast_init_scan.expect_fast_init_scan_state().return_const(fast_init_rx);

    engine.expect_fast_init_not_detected().returning(|| Box::pin(async {}));

    let (virtual_connection_sender, virtual_incoming_connection_rx) = mpsc::channel(1);
    let receiver = Arc::new(Mutex::new(virtual_incoming_connection_rx));
    // The manager spawns a task that loops on this method.
    // We use `try_recv` here as well for a non-blocking mock.
    connection_manager.expect_virtual_incoming_connection().returning(move || {
        let receiver_clone = receiver.clone();
        Box::pin(async move {
            let mut receiver = receiver_clone.lock().await;
            receiver.recv().await
        })
    });

    TestHarness {
        engine,
        connection_manager,
        fast_init_scan,
        fast_init_tx,
        virtual_connection_sender,
    }
}

#[tokio::test]
async fn new_handle_succeeds_and_updates_engine() {
    // Arrange
    let mut harness = setup();
    harness.engine.expect_set_request().times(1).returning(|_| Box::pin(async { Ok(()) }));
    harness.fast_init_scan.expect_enable_fast_init_scan().times(1).returning(|| ());
    harness.fast_init_scan.expect_disable_fast_init_scan().times(1).returning(|| ());
    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    // Act
    let request = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(1),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: None,
        },
        None,
    );
    let result = manager.new_handle(request).await;

    // Assert
    assert!(result.is_ok());
    assert_eq!(
        manager.registered_protocols().borrow().clone(),
        HashSet::from([DiscoveryProtocol::Presence { service_id: ServiceId::from(1) }])
    );

    // Mock expectations are verified on drop.
}

#[cfg(not(feature = "apple"))]
#[tokio::test]
async fn new_handle_fails_for_existing_protocol() {
    // Arrange
    let mut harness = setup();
    harness.engine.expect_set_request().times(1).returning(|_| Box::pin(async { Ok(()) }));
    harness.fast_init_scan.expect_enable_fast_init_scan().times(1).returning(|| ());
    harness.fast_init_scan.expect_disable_fast_init_scan().times(1).returning(|| ());

    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    let request = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(1),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: None,
        },
        None,
    );
    // Create the first handle successfully.
    let _handle1 = manager.new_handle(request.clone()).await.unwrap();

    // Act: Try to create another handle with the same protocol.
    let result = manager.new_handle(request).await;

    // Assert
    assert!(matches!(result, Err(BroadcastError::ExistingProtocol { .. })));
}

#[tokio::test]
async fn close_handle_succeeds_and_updates_engine() {
    // Arrange
    let mut harness = setup();
    let mut seq = Sequence::new();

    // Expect one call for new_handle, and one for close.
    harness
        .engine
        .expect_set_request()
        .withf(|req| !req.is_empty())
        .times(1)
        .returning(|_| Box::pin(async { Ok(()) }))
        .in_sequence(&mut seq);
    harness
        .engine
        .expect_set_request()
        .withf(|req| req.is_empty())
        .times(1)
        .returning(|_| Box::pin(async { Ok(()) }))
        .in_sequence(&mut seq);
    harness.fast_init_scan.expect_enable_fast_init_scan().returning(|| ());
    harness.fast_init_scan.expect_disable_fast_init_scan().times(2).returning(|| ());

    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    let request = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(1),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: None,
        },
        None,
    );
    let handle = manager.new_handle(request).await.unwrap();

    assert_eq!(
        manager.registered_protocols().borrow().clone(),
        HashSet::from([DiscoveryProtocol::Presence { service_id: ServiceId::from(1) }])
    );

    // Act
    handle.close().await;

    assert!(manager.registered_protocols().borrow().is_empty());

    // Assert: Mock expectations are verified on drop.
}

#[tokio::test]
async fn fast_init_scan_event_is_reported() {
    // Arrange
    let mut harness = setup();
    harness.fast_init_scan.expect_disable_fast_init_scan().returning(|| ());
    harness.fast_init_scan.expect_enable_fast_init_scan().returning(|| ());
    harness.engine.expect_set_request().times(1).returning(|_| Box::pin(async { Ok(()) }));
    // Expect that the engine is notified of the detected service ID.
    harness
        .engine
        .expect_fast_init_detected()
        .withf(|services| services.contains(&ServiceId::from(9)))
        .times(1)
        .returning(|_| Box::pin(async {}));

    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    let request = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(9),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: Some(HashSet::from([
                DeviceCapability::Camera,
                DeviceCapability::Speaker,
            ])),
        },
        None,
    );
    let handle = manager.new_handle(request).await.unwrap();
    let mut discovery_rx = handle.nearby_active_discovery();

    // Assert initial state is Absent
    assert_eq!(*discovery_rx.borrow(), NearbyActiveDiscovery::Absent);

    // Act
    // Simulate a FastInitScan event for the matching service ID.
    let proximity_info =
        ProximityInfo { proximity: Proximity::WithInReach, accuracy: RangingAccuracy::High };
    let mut active_services = HashMap::new();
    active_services.insert(
        ServiceId::from(9),
        (HashSet::from([DeviceCapability::Camera]), Some(proximity_info)),
    );
    let new_state =
        FastInitScanState::Detected { discovery_type: DiscoveryType::Active, active_services };
    harness.fast_init_tx.send(new_state).unwrap();

    // Assert
    // Wait for the watch channel to be updated.
    tokio::time::timeout(std::time::Duration::from_secs(1), discovery_rx.changed())
        .await
        .unwrap()
        .unwrap();

    let final_state = discovery_rx.borrow().clone();
    assert_eq!(
        final_state,
        NearbyActiveDiscovery::Present {
            proximity: Some(proximity_info),
            required_capabilities: HashSet::from([DeviceCapability::Camera])
        }
    );

    // Act: Change state to None
    harness.fast_init_tx.send(FastInitScanState::None).unwrap();
    discovery_rx.changed().await.unwrap();

    // Assert
    assert_eq!(*discovery_rx.borrow(), NearbyActiveDiscovery::Absent);
}

#[tokio::test(start_paused = true)]
async fn incoming_virtual_connection_is_handled() {
    // Arrange
    let mut harness = setup();
    harness.engine.expect_set_request().times(1).returning(|_| Box::pin(async { Ok(()) }));
    harness.fast_init_scan.expect_enable_fast_init_scan().times(1).returning(|| ());
    harness.fast_init_scan.expect_disable_fast_init_scan().times(1).returning(|| ());

    // The protocol that our broadcast handle will use.
    let broadcast_protocol = BroadcastProtocol::Presence {
        service_id: ServiceId::from(1),
        data_elements: Default::default(),
        visibility_scope: VisibilityScope::Public,
        device_capabilities: None,
    };
    // The discovery protocol that the connection manager will report for the incoming connection.
    // This must match the broadcast protocol for the connection to be routed correctly.
    let discovery_protocol: DiscoveryProtocol = (&broadcast_protocol).into();

    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    let request = BroadcastRequest::new(broadcast_protocol, None);

    let mut handle = manager.new_handle(request).await.unwrap();

    // Act
    // Simulate the connection manager reporting a virtual incoming connection.
    harness
        .virtual_connection_sender
        .send((discovery_protocol, Box::new(MockConnectionHandle::new())))
        .await
        .unwrap();

    let mut incoming_connections = handle.incoming_connections().unwrap();

    // Assert
    // The background task in the manager will process the connection. We can await the result
    // on the broadcast handle's `incoming_connection` method.
    // We use a timeout to prevent the test from hanging if the event is not received.
    let result =
        tokio::time::timeout(std::time::Duration::from_secs(1), incoming_connections.recv()).await;

    assert!(result.is_ok(), "Test timed out waiting for incoming connection");
    assert!(result.unwrap().is_some(), "Did not receive a connection handle");
}

#[cfg(feature = "apple")]
#[tokio::test]
async fn new_handle_fails_for_second_handle_on_apple() {
    // Arrange
    let mut harness = setup();
    harness.engine.expect_set_request().times(1).returning(|_| Box::pin(async { Ok(()) }));
    harness.fast_init_scan.expect_enable_fast_init_scan().times(1).return_const(());
    harness.fast_init_scan.expect_disable_fast_init_scan().times(1).return_const(());
    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    let request1 = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(1),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: None,
        },
        None,
    );
    // Create the first handle successfully.
    let _handle1 = manager.new_handle(request1).await.unwrap();

    // Act: Try to create another handle.
    let request2 = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(9),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: None,
        },
        None,
    );
    let result = manager.new_handle(request2).await;

    // Assert
    assert!(matches!(result, Err(BroadcastError::OnlySingleHandleAllowed)));
}

#[cfg(feature = "apple")]
#[tokio::test]
async fn new_handle_fails_for_non_public_visibility_on_apple() {
    // Arrange
    let harness = setup();
    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    // Act
    let request = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(9),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Private { provider: Some("".to_string()) }, // Non-public
            device_capabilities: None,
        },
        None,
    );
    let result = manager.new_handle(request).await;

    // Assert
    assert!(matches!(result, Err(BroadcastError::ApplePublicVisibilityRequired)));
}

#[tokio::test]
async fn fast_init_scan_enabled_and_disabled_with_presence_handle() {
    // Arrange
    let mut harness = setup();
    harness.engine.expect_set_request().times(2).returning(|_| Box::pin(async { Ok(()) }));
    harness.fast_init_scan.expect_enable_fast_init_scan().times(1).returning(|| ());
    harness.fast_init_scan.expect_disable_fast_init_scan().times(1).returning(|| ());

    let manager = BroadcastManagerImpl::new(
        Arc::new(harness.engine),
        Arc::new(harness.connection_manager),
        Arc::new(harness.fast_init_scan),
        Default::default(),
    );

    let request = BroadcastRequest::new(
        BroadcastProtocol::Presence {
            service_id: ServiceId::from(9),
            data_elements: Default::default(),
            visibility_scope: VisibilityScope::Public,
            device_capabilities: None,
        },
        None,
    );

    // Act
    let handle = manager.new_handle(request).await.unwrap();
    handle.close().await;

    // Assert
    // Mock expectations are verified on drop.
}
