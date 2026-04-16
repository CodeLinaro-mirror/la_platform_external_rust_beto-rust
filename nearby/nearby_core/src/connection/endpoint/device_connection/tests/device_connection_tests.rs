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

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::device_connection::device_connection_impl::DeviceConnectionImpl;
use crate::connection::endpoint::device_connection::outgoing::{
    ClientConnectionInfo, OutgoingDeviceLinkState,
};
use crate::connection::endpoint::device_connection::tests::fakes::{
    FakeIncomingDeviceLink, FakeOutgoingDeviceLink, OutgoingDeviceLinkFuncCall,
};
use crate::connection::endpoint::device_connection::DeviceConnection;
use crate::connection::endpoint::protocol::{DeviceLinkStatus, ProtocolAuthenticationResult};
use crate::connection::endpoint::tests::fakes::{
    FakeCommunicationProtocolImpl, FakeServiceConnection, FakeSignalingChannel,
    DEVICE_CONNECTION_GLOBAL_LOCK,
};
use crate::connection::endpoint::{
    ChannelCloseSource, ConnectionStatusChange, EndpointRequest, InitialChannelResult,
    UnconfirmedRelationship,
};
use crate::connection::ConnectionError;
use crate::medium::{ConnectionInfo, ConnectionMedium, MockMediumManager, MockPhysicalSocket};
use crate::{
    ConnectionConstraints, ConnectionFailureCause, ConnectionTopologyConstraints, DiscoveryProtocol,
};
use common::data_elements::ServiceId;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use tokio::sync::{watch, Mutex as AsyncMutex};
use tokio::time::{sleep, Duration};

#[tokio::test(start_paused = true)]
async fn test_update_connection_info_called_on_change() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();

    let _device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let new_info =
        vec![ConnectionInfo::Tcp { ip_addr: IpAddr::V4("127.0.0.1".parse().unwrap()), port: 1234 }];
    connection_info_list_sender.send(new_info.clone()).unwrap();

    // Give some time for the monitoring task to run
    sleep(Duration::from_millis(100)).await;

    let last_call = FakeOutgoingDeviceLink::last_func_call();
    assert_eq!(last_call, Some(OutgoingDeviceLinkFuncCall::UpdateConnectionInfo(new_info)));
}

#[tokio::test(start_paused = true)]
async fn test_add_endpoint_pending() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::None);
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let request = EndpointRequest {
        discovery_protocol: DiscoveryProtocol::Presence { service_id: ServiceId(1) },
        connection_constraints: ConnectionConstraints::LowBandwidth,
        handshake_data: None,
        identity_handle: None,
    };

    let result = device_connection.add_endpoint(request).await.unwrap();

    assert!(matches!(result, InitialChannelResult::ConnectingOrQueued(_)));
}

#[tokio::test(start_paused = true)]
async fn test_add_endpoint_updates_constraints() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::None);
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let request = EndpointRequest {
        discovery_protocol: DiscoveryProtocol::Presence { service_id: ServiceId(1) },
        connection_constraints: ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::None,
        },
        handshake_data: None,
        identity_handle: None,
    };

    let _ = device_connection.add_endpoint(request).await.unwrap();

    let last_call = FakeOutgoingDeviceLink::last_func_call();
    assert_eq!(
        last_call,
        Some(OutgoingDeviceLinkFuncCall::UpdateConstraints(ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::None,
        }))
    );

    // Now establish physical link
    let mut socket = MockPhysicalSocket::new();
    let _ = socket.expect_reader().returning(|| {
        use crate::medium::MediumReader;
        use tokio::io::empty;
        MediumReader(Arc::new(AsyncMutex::new(Box::new(empty()))))
    });
    let _ = socket.expect_writer().returning(|| {
        use crate::medium::MediumWriter;
        use tokio::io::sink;
        MediumWriter(Arc::new(AsyncMutex::new(Box::new(sink()))))
    });
    let socket = Arc::new(socket);

    FakeCommunicationProtocolImpl::reset();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let service_connection = FakeServiceConnection::new(
        protocol.clone(),
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new()))),
    );

    FakeCommunicationProtocolImpl::set_connect_result(Ok((
        Box::new(service_connection),
        ProtocolAuthenticationResult::Unconfirmed {
            device_info: None,
            relationship: UnconfirmedRelationship::Public,
            pin_code: "1234".to_string(),
            handshake_data: None,
        },
    )));

    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::PhysicalLinkEstablished {
        medium: ConnectionMedium::BleL2cap,
        client_connection_info: ClientConnectionInfo::Socket(socket),
    });

    // Give some time for the monitoring task to run
    sleep(Duration::from_millis(100)).await;

    let last_call = FakeOutgoingDeviceLink::last_func_call();
    assert_eq!(last_call, Some(OutgoingDeviceLinkFuncCall::BindSignalingChannel));
}

#[tokio::test(start_paused = true)]
async fn test_add_pending_endpoint_cancellation() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::None);
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let mut status_rx = device_connection.endpoint_status_receiver().unwrap();

    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let request = EndpointRequest {
        discovery_protocol: protocol.clone(),
        connection_constraints: ConnectionConstraints::LowBandwidth,
        handshake_data: None,
        identity_handle: None,
    };

    let result = device_connection.add_endpoint(request).await.unwrap();

    if let InitialChannelResult::ConnectingOrQueued(channel) = result {
        let cancellation_token = channel.cancellation_token();
        cancellation_token.cancel();
    } else {
        panic!("Expected ConnectingOrQueued result");
    }

    // Give some time for the cancellation task to run
    sleep(Duration::from_millis(100)).await;

    let last_call = FakeOutgoingDeviceLink::last_func_call();
    assert_eq!(last_call, Some(OutgoingDeviceLinkFuncCall::Disconnect));

    let status_update = status_rx.try_recv().unwrap();
    assert_eq!(
        status_update,
        (protocol, ConnectionStatusChange::Closed(ChannelCloseSource::Local))
    );
}

#[tokio::test(start_paused = true)]
async fn test_add_endpoint_physical_link_established() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    let mut socket = MockPhysicalSocket::new();
    let _ = socket.expect_reader().returning(|| {
        use crate::medium::MediumReader;
        use tokio::io::empty;
        MediumReader(Arc::new(AsyncMutex::new(Box::new(empty()))))
    });
    let _ = socket.expect_writer().returning(|| {
        use crate::medium::MediumWriter;
        use tokio::io::sink;
        MediumWriter(Arc::new(AsyncMutex::new(Box::new(sink()))))
    });
    let socket = Arc::new(socket);
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::PhysicalLinkEstablished {
        medium: ConnectionMedium::BleL2cap,
        client_connection_info: ClientConnectionInfo::Socket(socket),
    });

    FakeCommunicationProtocolImpl::reset();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let service_connection = FakeServiceConnection::new(
        protocol.clone(),
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new()))),
    );
    let service_connection_clone = service_connection.clone();

    FakeCommunicationProtocolImpl::set_connect_result(Ok((
        Box::new(service_connection),
        ProtocolAuthenticationResult::Unconfirmed {
            device_info: None,
            relationship: UnconfirmedRelationship::Public,
            pin_code: "1234".to_string(),
            handshake_data: None,
        },
    )));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let mut status_rx = device_connection.endpoint_status_receiver().unwrap();

    let request = EndpointRequest {
        discovery_protocol: protocol.clone(),
        connection_constraints: ConnectionConstraints::LowBandwidth,
        handshake_data: None,
        identity_handle: None,
    };

    let result = device_connection.add_endpoint(request).await.unwrap();

    assert!(matches!(result, InitialChannelResult::AuthenticationResult(_)));
    assert_eq!(
        FakeOutgoingDeviceLink::last_func_call(),
        Some(OutgoingDeviceLinkFuncCall::BindSignalingChannel)
    );

    // Trigger close
    service_connection_clone.trigger_close(ChannelCloseSource::Remote { reason: None });

    // Give some time for the monitoring task to run
    sleep(Duration::from_millis(100)).await;

    let status_update = status_rx.try_recv().unwrap();
    assert_eq!(
        status_update,
        (protocol, ConnectionStatusChange::Closed(ChannelCloseSource::Remote { reason: None }))
    );
}

#[tokio::test(start_paused = true)]
async fn test_medium_failure_notifies_link() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    let mut socket = MockPhysicalSocket::new();
    let _ = socket.expect_reader().returning(|| {
        use crate::medium::MediumReader;
        use tokio::io::empty;
        MediumReader(Arc::new(AsyncMutex::new(Box::new(empty()))))
    });
    let _ = socket.expect_writer().returning(|| {
        use crate::medium::MediumWriter;
        use tokio::io::sink;
        MediumWriter(Arc::new(AsyncMutex::new(Box::new(sink()))))
    });
    let socket = Arc::new(socket);
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::PhysicalLinkEstablished {
        medium: ConnectionMedium::BleL2cap,
        client_connection_info: ClientConnectionInfo::Socket(socket),
    });

    FakeCommunicationProtocolImpl::reset();
    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let signaling_channel = FakeSignalingChannel::new();
    signaling_channel.set_status(DeviceLinkStatus::Connected);
    let service_connection = FakeServiceConnection::new(
        protocol.clone(),
        Arc::new(AsyncMutex::new(Box::new(signaling_channel.clone()))),
    );

    FakeCommunicationProtocolImpl::set_connect_result(Ok((
        Box::new(service_connection),
        ProtocolAuthenticationResult::Unconfirmed {
            device_info: None,
            relationship: UnconfirmedRelationship::Public,
            pin_code: "1234".to_string(),
            handshake_data: None,
        },
    )));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let request = EndpointRequest {
        discovery_protocol: protocol,
        connection_constraints: ConnectionConstraints::LowBandwidth,
        handshake_data: None,
        identity_handle: None,
    };

    let _ = device_connection.add_endpoint(request).await.unwrap();
    sleep(Duration::from_millis(100)).await;

    // Trigger medium failure
    signaling_channel.set_status(DeviceLinkStatus::MediumFailed);

    // Give some time for the monitoring task to run
    sleep(Duration::from_millis(100)).await;

    // Verify notify_medium_failed was called
    let last_call = FakeOutgoingDeviceLink::last_func_call();
    assert_eq!(last_call, Some(OutgoingDeviceLinkFuncCall::NotifyMediumFailed));
}

#[tokio::test(start_paused = true)]
async fn test_link_failed_notifies_all_endpoints() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::None);
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let mut status_rx = device_connection.endpoint_status_receiver().unwrap();

    // 1. Add a pending endpoint
    let protocol_pending = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let request_pending = EndpointRequest {
        discovery_protocol: protocol_pending.clone(),
        connection_constraints: ConnectionConstraints::LowBandwidth,
        handshake_data: None,
        identity_handle: None,
    };
    let _ = device_connection.add_endpoint(request_pending).await.unwrap();

    // 2. Establish physical link and add a connected endpoint
    let mut socket = MockPhysicalSocket::new();
    let _ = socket.expect_reader().returning(|| {
        use crate::medium::MediumReader;
        use tokio::io::empty;
        MediumReader(Arc::new(AsyncMutex::new(Box::new(empty()))))
    });
    let _ = socket.expect_writer().returning(|| {
        use crate::medium::MediumWriter;
        use tokio::io::sink;
        MediumWriter(Arc::new(AsyncMutex::new(Box::new(sink()))))
    });
    let socket = Arc::new(socket);
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::PhysicalLinkEstablished {
        medium: ConnectionMedium::BleL2cap,
        client_connection_info: ClientConnectionInfo::Socket(socket),
    });

    FakeCommunicationProtocolImpl::reset();
    let protocol_connected = DiscoveryProtocol::Presence { service_id: ServiceId(2) };
    FakeCommunicationProtocolImpl::set_connect_result(Ok((
        Box::new(FakeServiceConnection::new(
            protocol_connected.clone(),
            Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new()))),
        )),
        ProtocolAuthenticationResult::Authenticated {
            device_info: None,
            relationship:
                crate::connection::endpoint::AuthenticatedRelationship::MutualAcquaintances,
            identity_provider: None,
            handshake_data: None,
        },
    )));

    let request_connected = EndpointRequest {
        discovery_protocol: protocol_connected.clone(),
        connection_constraints: ConnectionConstraints::LowBandwidth,
        handshake_data: None,
        identity_handle: None,
    };
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));
    let _ = device_connection.add_endpoint(request_connected).await.unwrap();

    // 3. Trigger link failure
    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::Failed {
        e: ConnectionError::ConnectionFailed {
            info: ConnectionInfo::Udp {
                ip_addr: IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
                port: 1234,
            },
            description: "".to_string(),
        },
    });

    // Give some time for the monitoring task to run
    sleep(Duration::from_millis(100)).await;

    // 4. Verify all endpoints notified of closure
    let mut received_protocols = HashSet::new();
    while let Ok((protocol, status)) = status_rx.try_recv() {
        assert_eq!(
            status,
            ConnectionStatusChange::Closed(ChannelCloseSource::Failure {
                cause: ConnectionFailureCause::MediumFailure
            })
        );
        received_protocols.insert(protocol);
    }

    assert_eq!(received_protocols.len(), 2);
    assert!(received_protocols.contains(&protocol_pending));
    assert!(received_protocols.contains(&protocol_connected));
}

#[tokio::test(start_paused = true)]
async fn test_add_incoming_endpoint_binds_signaling_channel() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeIncomingDeviceLink::reset();

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let service_connection = FakeServiceConnection::new(
        protocol.clone(),
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new()))),
    );

    let auth_result = ProtocolAuthenticationResult::Authenticated {
        device_info: None,
        relationship: crate::connection::endpoint::AuthenticatedRelationship::MutualAcquaintances,
        identity_provider: None,
        handshake_data: None,
    };

    let _ = device_connection
        .add_incoming_endpoint(
            ConnectionMedium::BleL2cap,
            Box::new(service_connection),
            auth_result,
        )
        .await;

    assert_eq!(
        FakeIncomingDeviceLink::last_func_call(),
        Some(crate::connection::endpoint::device_connection::tests::fakes::IncomingDeviceLinkFuncCall::BindSignalingChannel)
    );
}

#[tokio::test(start_paused = true)]
async fn test_bandwidth_upgrade_failed_on_best_effort() {
    let _lock = DEVICE_CONNECTION_GLOBAL_LOCK.lock().await;
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let medium_manager = Arc::new(MockMediumManager::new());
    let (_connection_info_list_sender, connection_info_list_receiver) = watch::channel(vec![]);
    let adhoc_network_manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        medium_manager.clone(),
        protocol_impl.clone(),
    )));
    let migration_lock = Arc::new(AsyncMutex::new(()));

    FakeOutgoingDeviceLink::reset();
    FakeIncomingDeviceLink::reset();
    FakeCommunicationProtocolImpl::reset();

    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::None);
    FakeOutgoingDeviceLink::set_update_constraints_result(Ok(()));

    let protocol = DiscoveryProtocol::Presence { service_id: ServiceId(1) };
    let service_connection = FakeServiceConnection::new(
        protocol.clone(),
        Arc::new(AsyncMutex::new(Box::new(FakeSignalingChannel::new()))),
    );

    FakeCommunicationProtocolImpl::set_connect_result(Ok((
        Box::new(service_connection),
        ProtocolAuthenticationResult::Authenticated {
            device_info: None,
            relationship:
                crate::connection::endpoint::AuthenticatedRelationship::MutualAcquaintances,
            identity_provider: None,
            handshake_data: None,
        },
    )));

    let mut device_connection =
        DeviceConnectionImpl::<FakeOutgoingDeviceLink, FakeIncomingDeviceLink>::new(
            protocol_impl,
            medium_manager,
            connection_info_list_receiver,
            adhoc_network_manager,
            migration_lock,
        );

    let mut status_rx = device_connection.endpoint_status_receiver().unwrap();

    let request = EndpointRequest {
        discovery_protocol: protocol.clone(),
        connection_constraints: ConnectionConstraints::HighBandwidth {
            ip_network: true,
            mobility: false,
            topology: ConnectionTopologyConstraints::None,
        },
        handshake_data: None,
        identity_handle: None,
    };

    let _ = device_connection.add_endpoint(request).await.unwrap();

    // Established physical link, but best_effort is true and medium is still low bandwidth
    let mut socket = MockPhysicalSocket::new();
    let _ = socket.expect_reader().returning(|| {
        use crate::medium::MediumReader;
        use tokio::io::empty;
        MediumReader(Arc::new(AsyncMutex::new(Box::new(empty()))))
    });
    let _ = socket.expect_writer().returning(|| {
        use crate::medium::MediumWriter;
        use tokio::io::sink;
        MediumWriter(Arc::new(AsyncMutex::new(Box::new(sink()))))
    });
    let socket = Arc::new(socket);

    FakeOutgoingDeviceLink::set_state(OutgoingDeviceLinkState::Connected {
        medium: ConnectionMedium::BleL2cap,
        client_connection_info: ClientConnectionInfo::Socket(socket),
        best_effort: true,
    });

    // Give some time for the monitoring task to run
    sleep(Duration::from_millis(100)).await;

    // Verify upgrade failed was reported
    let status_update = status_rx.try_recv().unwrap();
    assert_eq!(
        status_update,
        (protocol, ConnectionStatusChange::BandwidthUpgradeFailed { should_close: true })
    );
}
