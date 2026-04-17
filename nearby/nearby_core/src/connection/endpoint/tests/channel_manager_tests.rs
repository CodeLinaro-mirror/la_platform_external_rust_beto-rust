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

use crate::connection::endpoint::channel_manager::EndpointChannelManagerImpl;
use crate::connection::endpoint::protocol::ProtocolAuthenticationResult;
use crate::connection::endpoint::tests::fakes::{
    DeviceConnectionFuncCall, FakeCommunicationProtocolImpl, FakeCommunicationProtocolImplCreator,
    FakeDeviceConnection, FakeServer, FakeServiceConnection, FakeSignalingChannel,
    DEVICE_CONNECTION_GLOBAL_LOCK,
};
use crate::connection::endpoint::{EndpointChannelManager, EndpointRequest, InitialChannelResult};
use crate::connection::tests::fakes::FakeConnectingOrQueuedEndpointChannel;
use crate::discovery::DeviceUniqueId;
use crate::fakes::medium::FakeMediumManager;
use crate::{ConnectionConstraints, ConnectionTopologyConstraints, DiscoveryProtocol, ServiceId};
use identity_codec::api::MockCodec;
use identity_manager::types::StableDeviceId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::watch;

fn init_logging() {
    let _ = env_logger::builder().is_test(true).try_init();
}

#[tokio::test(start_paused = true)]
async fn test_create_outgoing_connection_success() {
    init_logging();
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    FakeDeviceConnection::reset();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let identity_codec = Arc::new(MockCodec::new());
    let (_, connection_info_listener) = watch::channel(HashMap::new());
    let (_, registered_discovery_protocol_listener) = watch::channel(HashSet::new());

    let manager = EndpointChannelManagerImpl::<
        FakeDeviceConnection,
        FakeCommunicationProtocolImplCreator,
    >::new(
        medium_manager,
        identity_codec,
        connection_info_listener,
        registered_discovery_protocol_listener,
    );

    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let request = EndpointRequest::new(
        DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
        ConnectionConstraints::LowBandwidth,
        None,
        None,
    );

    // Mock initial channel result
    FakeDeviceConnection::set_add_endpoint_result(Err(
        crate::connection::ConnectionError::DeviceNotConnectable,
    ));

    let result =
        manager.create_outgoing_connection(device_unique_id.clone(), request.clone()).await;

    assert!(result.is_err());

    // Verify calls
    let call = FakeDeviceConnection::last_func_call().unwrap();
    if let DeviceConnectionFuncCall::AddEndpoint(req) = call {
        assert_eq!(
            req.discovery_protocol,
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) }
        );
    } else {
        panic!("Expected AddEndpoint call, got {call:?}");
    }

    let call = FakeDeviceConnection::last_func_call().unwrap();
    assert!(matches!(call, DeviceConnectionFuncCall::New));
}

#[tokio::test(start_paused = true)]
async fn test_create_outgoing_connection_already_exists() {
    init_logging();
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    FakeDeviceConnection::reset();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let identity_codec = Arc::new(MockCodec::new());
    let (_, connection_info_listener) = watch::channel(HashMap::new());
    let (_, registered_discovery_protocol_listener) = watch::channel(HashSet::new());

    let manager = EndpointChannelManagerImpl::<
        FakeDeviceConnection,
        FakeCommunicationProtocolImplCreator,
    >::new(
        medium_manager,
        identity_codec,
        connection_info_listener,
        registered_discovery_protocol_listener,
    );

    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let request1 = EndpointRequest::new(
        DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
        ConnectionConstraints::LowBandwidth,
        None,
        None,
    );

    // Mock successful initial channel result for first call
    FakeDeviceConnection::set_add_endpoint_result(Ok(InitialChannelResult::ConnectingOrQueued(
        Box::new(FakeConnectingOrQueuedEndpointChannel::new(false)),
    )));
    let _ = manager.create_outgoing_connection(device_unique_id.clone(), request1).await;

    // Second request for the same device but different protocol
    let request2 = EndpointRequest::new(
        DiscoveryProtocol::Presence { service_id: ServiceId::from(9) },
        ConnectionConstraints::LowBandwidth,
        None,
        None,
    );

    FakeDeviceConnection::set_add_endpoint_result(Ok(InitialChannelResult::ConnectingOrQueued(
        Box::new(FakeConnectingOrQueuedEndpointChannel::new(false)),
    )));
    let _ = manager.create_outgoing_connection(device_unique_id.clone(), request2).await;

    // Verify calls
    // The sequence should be: New, AddEndpoint(request1), AddEndpoint(request2)
    // last_func_call pops in reverse: AddEndpoint(request2), AddEndpoint(request1), New

    let call = FakeDeviceConnection::last_func_call().unwrap();
    if let DeviceConnectionFuncCall::AddEndpoint(req) = call {
        assert_eq!(
            req.discovery_protocol,
            DiscoveryProtocol::Presence { service_id: ServiceId::from(9) }
        );
    } else {
        panic!("Expected AddEndpoint call for request2, got {call:?}");
    }

    let call = FakeDeviceConnection::last_func_call().unwrap();
    if let DeviceConnectionFuncCall::AddEndpoint(req) = call {
        assert_eq!(
            req.discovery_protocol,
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) }
        );
    } else {
        panic!("Expected AddEndpoint call for request1, got {call:?}");
    }

    let call = FakeDeviceConnection::last_func_call().unwrap();
    assert!(matches!(call, DeviceConnectionFuncCall::New));

    // There should be no more "New" calls
    assert!(FakeDeviceConnection::last_func_call().is_none());
}

#[tokio::test(start_paused = true)]
async fn test_virtual_incoming_connection() {
    init_logging();
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    FakeDeviceConnection::reset();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let identity_codec = Arc::new(MockCodec::new());
    let (_, connection_info_listener) = watch::channel(HashMap::new());
    let (_, registered_discovery_protocol_listener) =
        watch::channel(HashSet::from([DiscoveryProtocol::Presence {
            service_id: ServiceId::from(1),
        }]));

    // 1. Simulate active server socket
    let (active_sockets_tx, active_sockets_rx) = tokio::sync::mpsc::channel(1);
    medium_manager.set_active_server_sockets_receiver(active_sockets_rx);

    // Also set broadcasting networks receiver to prevent panic
    let (_broadcasting_networks_tx, broadcasting_networks_rx) = tokio::sync::mpsc::channel(1);
    medium_manager.set_broadcasting_networks_receiver(broadcasting_networks_rx);

    let mut manager = EndpointChannelManagerImpl::<
        FakeDeviceConnection,
        FakeCommunicationProtocolImplCreator,
    >::new(
        medium_manager.clone(),
        identity_codec,
        connection_info_listener,
        registered_discovery_protocol_listener,
    );

    // 2. Trigger server setup via active socket event
    let (_broadcast_state_tx, broadcast_state_rx) = watch::channel(true);
    let socket = crate::medium::ServerSocket::Custom(tokio::sync::mpsc::channel(1).1);

    // Simulate incoming connection on the server
    let (incoming_conn_tx, incoming_conn_rx) = tokio::sync::mpsc::channel(1);

    FakeCommunicationProtocolImpl::set_setup_server_result(Ok(Box::new(FakeServer::new(
        incoming_conn_rx,
    ))));

    active_sockets_tx
        .send(crate::medium::BroadcastingActiveSockets {
            server_socket: socket,
            medium: Default::default(),
            broadcast_state: broadcast_state_rx,
            communication_protocol: crate::connection::CommunicationProtocol::Unified,
        })
        .await
        .unwrap();

    // 3. Send an incoming connection to the server
    let device_id = DeviceUniqueId::Stable(StableDeviceId::new([2; 16]));
    let service_connection = Box::new(FakeServiceConnection::new(
        DiscoveryProtocol::Presence { service_id: ServiceId(1) },
        Arc::new(tokio::sync::Mutex::new(Box::new(FakeSignalingChannel::new()))),
    ));

    let auth_data = ProtocolAuthenticationResult::Authenticated {
        device_info: None,
        relationship: crate::connection::endpoint::AuthenticatedRelationship::MutualAcquaintances,
        identity_provider: None,
        handshake_data: None,
    };

    // We need to wait for the server to be set up before sending the incoming connection.
    // Since everything is async, we might need a small delay or a way to sync.
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    incoming_conn_tx.send((device_id.clone(), service_connection, auth_data)).await.unwrap();

    // 4. Verify virtual connection reported
    // We need to wait for the manager to process the incoming connection.
    let mut virtual_connections = manager.virtual_connections().unwrap();
    let incoming_info =
        tokio::time::timeout(tokio::time::Duration::from_secs(1), virtual_connections.recv())
            .await
            .expect("Timed out waiting for virtual connection")
            .expect("Stream closed");

    assert_eq!(incoming_info.device_unique_id, device_id);
    match incoming_info.discovery_protocol {
        DiscoveryProtocol::Presence { service_id } => assert_eq!(service_id, ServiceId::from(1)),
    }
}

#[tokio::test(start_paused = true)]
async fn test_update_connection_constraints() {
    init_logging();
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    FakeDeviceConnection::reset();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let identity_codec = Arc::new(MockCodec::new());
    let (_, connection_info_listener) = watch::channel(HashMap::new());
    let (_, registered_discovery_protocol_listener) = watch::channel(HashSet::new());

    let manager = EndpointChannelManagerImpl::<
        FakeDeviceConnection,
        FakeCommunicationProtocolImplCreator,
    >::new(
        medium_manager,
        identity_codec,
        connection_info_listener,
        registered_discovery_protocol_listener,
    );

    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let request = EndpointRequest::new(
        DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
        ConnectionConstraints::LowBandwidth,
        None,
        None,
    );

    // 1. Establish connection first
    FakeDeviceConnection::set_add_endpoint_result(Ok(InitialChannelResult::ConnectingOrQueued(
        Box::new(FakeConnectingOrQueuedEndpointChannel::new(false)),
    )));
    let _ = manager.create_outgoing_connection(device_unique_id.clone(), request).await.unwrap();

    // 2. Update constraints
    manager
        .update_connection_constraints(
            device_unique_id.clone(),
            DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
            ConnectionConstraints::HighBandwidth {
                ip_network: true,
                mobility: true,
                topology: ConnectionTopologyConstraints::None,
            },
            false,
        )
        .await
        .unwrap();

    // 3. Verify delegation
    let call = FakeDeviceConnection::last_func_call().unwrap();
    if let DeviceConnectionFuncCall::UpdateConnectionConstraints(
        protocol,
        constraints,
        is_incoming,
    ) = call
    {
        assert_eq!(protocol, DiscoveryProtocol::Presence { service_id: ServiceId::from(1) });
        assert_eq!(
            constraints,
            ConnectionConstraints::HighBandwidth {
                ip_network: true,
                mobility: true,
                topology: ConnectionTopologyConstraints::None,
            }
        );
        assert!(!is_incoming);
    } else {
        panic!("Expected UpdateConnectionConstraints call, got {call:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn test_adhoc_network_incoming_connection() {
    init_logging();
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    FakeDeviceConnection::reset();
    let medium_manager = Arc::new(FakeMediumManager::new());
    let identity_codec = Arc::new(MockCodec::new());
    let (_, connection_info_listener) = watch::channel(HashMap::new());
    let (_, registered_discovery_protocol_listener) =
        watch::channel(HashSet::from([DiscoveryProtocol::Presence {
            service_id: ServiceId::from(1),
        }]));

    let mut manager = EndpointChannelManagerImpl::<
        FakeDeviceConnection,
        FakeCommunicationProtocolImplCreator,
    >::new(
        medium_manager.clone(),
        identity_codec,
        connection_info_listener,
        registered_discovery_protocol_listener,
    );

    let device_unique_id = DeviceUniqueId::Stable(StableDeviceId::new([1; 16]));
    let request = EndpointRequest::new(
        DiscoveryProtocol::Presence { service_id: ServiceId::from(1) },
        ConnectionConstraints::LowBandwidth,
        None,
        None,
    );

    // 1. Establish initial connection to trigger FakeDeviceConnection creation and AdhocNetworkManager capture
    FakeDeviceConnection::set_add_endpoint_result(Ok(InitialChannelResult::ConnectingOrQueued(
        Box::new(FakeConnectingOrQueuedEndpointChannel::new(false)),
    )));
    let _ = manager.create_outgoing_connection(device_unique_id.clone(), request).await.unwrap();

    let adhoc_manager =
        FakeDeviceConnection::adhoc_network_manager().expect("Adhoc manager should be captured");

    // 2. Request a network
    let network_request = crate::connection::endpoint::adhoc_network::NetworkRequest::Host(
        crate::medium::NetworkHostConfig::WifiDirect {
            ssid: "test_ssid".to_string(),
            password: "test_password".to_string(),
            frequency: Some(2412),
        },
    );

    // Simulate medium manager supporting host_network
    let network_info = crate::medium::NetworkInfo {
        network_type: crate::medium::NetworkType::WifiDirect,
        network_role: crate::medium::NetworkRole::Host,
        ip_address: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 1)),
    };
    medium_manager.set_host_network_result(Ok(Box::new(crate::fakes::medium::FakeNetwork::new(
        network_info,
    ))));

    let handle = crate::connection::endpoint::adhoc_network::AdhocNetworkManager::request_network(
        adhoc_manager,
        network_request,
        tokio_util::sync::CancellationToken::new(),
    )
    .await
    .unwrap();

    // 3. Host a server on the ad-hoc network
    let (incoming_conn_tx, incoming_conn_rx) = tokio::sync::mpsc::channel(1);

    FakeCommunicationProtocolImpl::set_setup_server_result(Ok(Box::new(FakeServer::new(
        incoming_conn_rx,
    ))));

    let _local_addr = handle.host_server().await.unwrap();

    // 4. Send an incoming connection on that server
    let incoming_device_id = DeviceUniqueId::Stable(StableDeviceId::new([3; 16]));
    let service_connection = Box::new(FakeServiceConnection::new(
        DiscoveryProtocol::Presence { service_id: ServiceId(1) },
        Arc::new(tokio::sync::Mutex::new(Box::new(FakeSignalingChannel::new()))),
    ));

    let auth_data = ProtocolAuthenticationResult::Authenticated {
        device_info: None,
        relationship: crate::connection::endpoint::AuthenticatedRelationship::MutualAcquaintances,
        identity_provider: None,
        handshake_data: None,
    };

    // Small delay to allow manager tasks to process
    tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;

    incoming_conn_tx
        .send((incoming_device_id.clone(), service_connection, auth_data))
        .await
        .unwrap();

    // 5. Verify virtual connection reported
    let mut virtual_connections = manager.virtual_connections().unwrap();
    let incoming_info =
        tokio::time::timeout(tokio::time::Duration::from_secs(1), virtual_connections.recv())
            .await
            .expect("Timed out waiting for virtual connection")
            .expect("Stream closed");

    assert_eq!(incoming_info.device_unique_id, incoming_device_id);
    match incoming_info.discovery_protocol {
        DiscoveryProtocol::Presence { service_id } => assert_eq!(service_id, ServiceId::from(1)),
    }
}
