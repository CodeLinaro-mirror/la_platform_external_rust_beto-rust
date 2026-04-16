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

use crate::broadcast::MockBroadcastManager;
use crate::connection::{ConnectionError, MockConnectionManager};
use crate::discovery::{ConnectionPrerequisites, DeviceUniqueId, MockDiscoveryManager};
use crate::fakes::create_test_device;
use crate::service::{set_identity_manager, BetoCoreService};
use crate::system_state::MockSystemStateProvider;
use crate::{
    AlreadySubscribed, BetoCoreClient, BetoCoreError, BroadcastHandle, BroadcastProtocol,
    BroadcastRequest, ConnectionConstraints, ConnectionEvent, ConnectionHandle, ConnectionRequest,
    DiscoveryEvent, DiscoveryHandle, DiscoveryPriority, DiscoveryProtocol, DiscoveryRequest,
    NearbyActiveDiscovery, Payload, PayloadId, ServiceId, VisibilityScope,
};
use async_trait::async_trait;
use identity_common::definitions::{DeviceInfo, IdentityProviderConfig, ProviderName};
use identity_manager::{api::MockIdentityManager, types::StableDeviceId};
use identity_provider::api::MockIdentityProvider;
use mockall::mock;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::mpsc::Receiver;
use tokio::sync::watch;

// Mock Handles. These are needed by the mock managers.
mock! {
    pub BroadcastHandle {}
    #[async_trait]
    impl BroadcastHandle for BroadcastHandle {
        fn incoming_connections(&mut self) -> Result<Receiver<Box<dyn ConnectionHandle>>, AlreadySubscribed>;
        fn nearby_active_discovery(&self) -> watch::Receiver<NearbyActiveDiscovery>;
        async fn close(self: Box<Self>);
    }
}
mock! {
    pub DiscoveryHandle {}
    #[async_trait]
    impl DiscoveryHandle for DiscoveryHandle {
        fn events(&mut self) -> Result<Receiver<DiscoveryEvent>, AlreadySubscribed>;
        async fn update(&self, request: DiscoveryRequest) -> Result<(), BetoCoreError>;
        async fn close(self: Box<Self>);
    }
}
mock! {
    pub ConnectionHandle {}
    #[async_trait]
    impl ConnectionHandle for ConnectionHandle {
        fn box_clone(&self) -> Box<dyn ConnectionHandle>;
        async fn event(&self) -> Option<ConnectionEvent>;
        async fn update_connection_constraints(&self, connection_constraints: ConnectionConstraints) -> Result<(), BetoCoreError>;
        fn send(&self, payload: Payload) -> Result<(), BetoCoreError>;
        fn cancel(&self, payload_id: PayloadId) -> Result<(), BetoCoreError>;
        async fn close(self: Box<Self>, reason: Option<Vec<u8>>);
    }
}

/// A test harness that sets up the `NearbyCoreClient` with mock managers.
struct TestHarness {
    client: Arc<dyn BetoCoreClient>,
}

/// Sets up the test environment by creating a `NearbyCoreService` with the provided
/// mock managers and returns a client instance.
fn setup(
    broadcast_manager: Arc<MockBroadcastManager>,
    discovery_manager: Arc<MockDiscoveryManager>,
    connection_manager: Arc<MockConnectionManager>,
) -> TestHarness {
    let system_state_provider = MockSystemStateProvider::default();
    let service = BetoCoreService::new(
        discovery_manager,
        broadcast_manager,
        connection_manager,
        Arc::new(system_state_provider),
    );
    TestHarness { client: service.new_client() }
}

#[tokio::test]
async fn start_broadcast_delegates_to_manager() {
    let mut broadcast_manager = MockBroadcastManager::new();
    broadcast_manager.expect_new_handle().times(1).returning(|_| {
        // For this test, we just need to return a successful result.
        Ok(Box::new(MockBroadcastHandle::new()))
    });
    let harness = setup(
        Arc::new(broadcast_manager),
        Arc::new(MockDiscoveryManager::new()),
        Arc::new(MockConnectionManager::new()),
    );

    let result = harness
        .client
        .start_broadcast(BroadcastRequest::new(
            BroadcastProtocol::Presence {
                service_id: ServiceId::from(1),
                data_elements: Default::default(),
                visibility_scope: VisibilityScope::Public,
                device_capabilities: None,
            },
            None,
        ))
        .await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn start_discovery_delegates_to_manager() {
    // Arrange: Create a mock discovery manager and set expectations.
    let mut discovery_manager = MockDiscoveryManager::new();
    discovery_manager.expect_new_handle().times(1).returning(|_| {
        // For this test, we just need to return a successful result.
        Ok(Box::new(MockDiscoveryHandle::new()))
    });

    // Arrange: Set up the service with the mock manager.
    let harness = setup(
        Arc::new(MockBroadcastManager::new()),
        Arc::new(discovery_manager),
        Arc::new(MockConnectionManager::new()),
    );

    // Act: Call the method under test.
    let discovery_request = DiscoveryRequest {
        protocol: DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
        priority: DiscoveryPriority::Passive,
        visibility_scope: VisibilityScope::Public,
        zone_request: None,
        required_capabilities: HashSet::new(),
    };
    let result = harness.client.start_discovery(discovery_request).await;

    // Assert: Check that the operation was successful.
    // The mock verification happens automatically when the mock manager is dropped.
    assert!(result.is_ok());
}

#[tokio::test]
async fn connect_delegates_to_managers() {
    // Arrange: Create mocks for discovery and connection managers.
    let mut discovery_manager = MockDiscoveryManager::new();
    discovery_manager.expect_lookup_connection_prerequisites().times(1).returning(|_device| {
        Some(ConnectionPrerequisites {
            device_unique_id: DeviceUniqueId::Stable(StableDeviceId::new(123u128.to_be_bytes())),
            protocol: DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            identity_handle: None,
        })
    });

    let mut connection_manager = MockConnectionManager::new();
    connection_manager.expect_initiate_outgoing_connection().times(1).returning(|_, _, _, _| {
        Box::pin(async {
            let result: Result<Box<dyn ConnectionHandle>, ConnectionError> =
                Ok(Box::new(MockConnectionHandle::new()));
            result
        })
    });

    // Arrange: Set up the service with the mock managers.
    let harness = setup(
        Arc::new(MockBroadcastManager::new()),
        Arc::new(discovery_manager),
        Arc::new(connection_manager),
    );

    let device = create_test_device();
    let connection_request = ConnectionRequest::new(
        ConnectionConstraints::HighBandwidth {
            ip_network: false,
            mobility: false,
            topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
        },
        None,
        None,
    );
    let result = harness.client.connect(&device, connection_request).await;

    // Assert: Check that the operation was successful.
    assert!(result.is_ok());
}

#[tokio::test]
async fn connect_fails_when_prerequisites_not_found() {
    // Arrange: Create a mock discovery manager that finds no prerequisites.
    let mut discovery_manager = MockDiscoveryManager::new();
    discovery_manager.expect_lookup_connection_prerequisites().times(1).returning(|_device| None);

    // Arrange: Connection manager should not be called.
    let mut connection_manager = MockConnectionManager::new();
    connection_manager.expect_initiate_outgoing_connection().never();

    // Arrange: Set up the service with the mock managers.
    let harness = setup(
        Arc::new(MockBroadcastManager::new()),
        Arc::new(discovery_manager),
        Arc::new(connection_manager),
    );

    let device = create_test_device();
    let connection_request = ConnectionRequest::new(
        ConnectionConstraints::HighBandwidth {
            ip_network: false,
            mobility: false,
            topology: crate::ConnectionTopologyConstraints::HostRoleRequired,
        },
        None,
        None,
    );
    let result = harness.client.connect(&device, connection_request).await;

    // Assert: Check that the operation failed with the correct error.
    assert!(matches!(result, Err(BetoCoreError::PhysicalDeviceLookup(_))));
}

#[tokio::test]
#[cfg(feature = "encrypted_identity")]
async fn global_functions_delegate_to_identity_manager() {
    let mut identity_manager = MockIdentityManager::new();

    // Expectations
    identity_manager.expect_register_identity_provider().times(1).return_const(());
    identity_manager.expect_update_device_info().times(1).returning(|_| Ok(()));

    set_identity_manager(Arc::new(identity_manager));

    let mock_provider = MockIdentityProvider::new();

    crate::service::register_identity_provider(
        Box::new(mock_provider),
        IdentityProviderConfig {
            provider_name: ProviderName("com.google".to_string()),
            visibility_levels: vec![identity_common::definitions::VisibilityLevel::SelfScope],
        },
    );

    // 3. Update Device Info
    let device_info = DeviceInfo { device_name: "Test Device".to_string() };
    let result = crate::service::update_device_info(device_info).await;
    assert!(result.is_ok());
}
