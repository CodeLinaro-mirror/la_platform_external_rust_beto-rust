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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::medium::adhoc_network::{
    AdhocNetworkManager, AdhocNetworkManagerImpl, AdhocNetworkState, AdhocWifiCredentials,
    NetworkRequest, SERVER_SOCKET_TIMEOUT,
};
use crate::medium::tests::fake_wifi_direct_api::FakeWifiDirectMedium;
use crate::medium::{MediumError, NetworkRole, NetworkType};
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use unified_protocol_common::IOContext;
use wifi_aware::virtual_aware::{VirtualWifiAwareDevice, WifiAwareEnvironment};

#[tokio::test(start_paused = true)]
async fn test_request_network_hosts_successfully() -> anyhow::Result<()> {
    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let (incoming_tx, _incoming_rx) = tokio::sync::mpsc::channel(1);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct.clone()),
        None,
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let request = NetworkRequest::WifiDirectHost {
        ssid: "test_ssid".to_string(),
        password: "password".to_string(),
        frequency: Some(2412),
    };

    let handle = manager.request_network(request.clone(), CancellationToken::new()).await?;

    assert_eq!(handle.medium(), request.medium());

    let network_info = handle.network().lock().await.network_info();
    assert_eq!(network_info.network_type, NetworkType::WifiDirect);
    assert_eq!(network_info.network_role, NetworkRole::Host);
    assert_eq!(network_info.ip_address, "192.168.49.1".parse::<std::net::IpAddr>()?);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_request_network_fails_if_already_active() -> anyhow::Result<()> {
    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let (incoming_tx, _incoming_rx) = tokio::sync::mpsc::channel(1);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct.clone()),
        None,
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let request = NetworkRequest::WifiDirectHost {
        ssid: "test_ssid".to_string(),
        password: "password".to_string(),
        frequency: Some(2412),
    };

    let _handle = manager.request_network(request.clone(), CancellationToken::new()).await?;

    let second_request_result = manager.request_network(request, CancellationToken::new()).await;

    assert!(matches!(second_request_result, Err(MediumError::InvalidState)));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_request_existing_network() -> anyhow::Result<()> {
    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let (incoming_tx, _incoming_rx) = tokio::sync::mpsc::channel(1);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct.clone()),
        None,
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let request = NetworkRequest::WifiDirectHost {
        ssid: "test_ssid".to_string(),
        password: "password".to_string(),
        frequency: Some(2412),
    };

    let _handle1 = manager.request_network(request, CancellationToken::new()).await?;

    let handle2 = manager.request_existing_wfd_network().await;
    assert!(handle2.is_some());
    assert!(manager.network().await.is_some());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_network_teardown_when_all_handles_dropped() -> anyhow::Result<()> {
    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let (incoming_tx, _incoming_rx) = tokio::sync::mpsc::channel(1);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct.clone()),
        None,
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let request = NetworkRequest::WifiDirectHost {
        ssid: "test_ssid".to_string(),
        password: "password".to_string(),
        frequency: Some(2412),
    };

    let handle1 = manager.request_network(request, CancellationToken::new()).await?;
    let handle2 = manager
        .request_existing_wfd_network()
        .await
        .ok_or_else(|| anyhow::anyhow!("Expected existing network"))?;

    drop(handle1);
    tokio::task::yield_now().await;
    assert!(!fake_wifi_direct.lock().await.is_remove_group_called());

    drop(handle2);
    // The teardown happens in a spawned task, so we need to wait a bit or yield.
    tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

    assert!(fake_wifi_direct.lock().await.is_remove_group_called());
    assert!(manager.network().await.is_none());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_host_server_binds_and_notifies() -> anyhow::Result<()> {
    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let mut custom_group = crate::medium::tests::fake_wifi_direct_api::dummy_group();
    custom_group.owner_ip_addr = "127.0.0.1".parse()?;
    fake_wifi_direct.lock().await.set_create_group_result(Ok(custom_group));

    let (incoming_tx, mut incoming_rx) = tokio::sync::mpsc::channel(64);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct.clone()),
        None,
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let request = NetworkRequest::WifiDirectHost {
        ssid: "test_ssid".to_string(),
        password: "password".to_string(),
        frequency: Some(2412),
    };

    let handle = manager.request_network(request, CancellationToken::new()).await?;

    let addr = handle.host_server().await?;
    assert_eq!(addr.ip(), "127.0.0.1".parse::<std::net::IpAddr>()?);

    let mut listener = incoming_rx
        .try_recv()
        .map_err(|_| anyhow::anyhow!("Expected incoming connection listener"))?;
    assert_eq!(listener.medium(), handle.medium());
    assert!(listener.take_server_socket().is_some());

    // Second call returns same address
    let addr2 = handle.host_server().await?;
    assert_eq!(addr, addr2);
    assert!(incoming_rx.try_recv().is_err());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_host_server_timeout_reset_and_teardown() -> anyhow::Result<()> {
    let fake_wifi_direct = Arc::new(AsyncMutex::new(FakeWifiDirectMedium::new()));
    let mut custom_group = crate::medium::tests::fake_wifi_direct_api::dummy_group();
    custom_group.owner_ip_addr = "127.0.0.1".parse()?;
    fake_wifi_direct.lock().await.set_create_group_result(Ok(custom_group));

    let (incoming_tx, mut incoming_rx) = tokio::sync::mpsc::channel(64);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        Some(fake_wifi_direct.clone()),
        None,
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let request = NetworkRequest::WifiDirectHost {
        ssid: "test_ssid".to_string(),
        password: "password".to_string(),
        frequency: Some(2412),
    };

    let handle = manager.request_network(request, CancellationToken::new()).await?;

    // Call host_server the first time
    let _addr = handle.host_server().await?;

    let listener = incoming_rx
        .try_recv()
        .map_err(|_| anyhow::anyhow!("Expected incoming connection listener"))?;
    let active_state = listener.active_state();

    // Check it starts active
    assert!(*active_state.borrow());

    // Advance time by 1 second less than timeout.
    tokio::time::sleep(SERVER_SOCKET_TIMEOUT - std::time::Duration::from_secs(1)).await;
    assert!(*active_state.borrow());

    // Call host_server again, this should reset the timer back to timeouts
    let _addr2 = handle.host_server().await?;

    // Advance time by 4 seconds. Without reset, the timer would have expired.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert!(*active_state.borrow());

    // Advance time and restarted timer should have expired.
    tokio::time::sleep(SERVER_SOCKET_TIMEOUT - std::time::Duration::from_secs(3)).await;
    assert!(!*active_state.borrow());

    // Clean up by dropping the handle
    drop(handle);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_wifi_aware_publishing_subscribing_state() -> anyhow::Result<()> {
    let fake_wifi_aware =
        Arc::new(AsyncMutex::new(wifi_aware::virtual_aware::VirtualWifiAwareMedium::new(1234)));

    let (incoming_tx, _incoming_rx) = tokio::sync::mpsc::channel(1);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        Some(fake_wifi_aware.clone()),
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    assert_eq!(manager.state().await, AdhocNetworkState::None);

    let publish_config = wifi_aware::WifiAwarePublishConfig {
        service_name: "test_service".to_string(),
        service_info: vec![1, 2, 3],
        port: Some(1234),
        password: None,
        pairing_config: None,
    };
    let pub_handle =
        manager.start_wifi_aware_publishing(publish_config, CancellationToken::new()).await?;

    assert_eq!(
        manager.state().await,
        AdhocNetworkState::WifiAwareActive {
            is_publishing: true,
            is_subscribing: false,
            is_connected: false,
        }
    );

    let subscribe_config = wifi_aware::WifiAwareSubscribeConfig {
        service_name: "test_service".to_string(),
        service_info: None,
    };
    let sub_handle =
        manager.start_wifi_aware_subscribing(subscribe_config, CancellationToken::new()).await?;

    assert_eq!(
        manager.state().await,
        AdhocNetworkState::WifiAwareActive {
            is_publishing: true,
            is_subscribing: true,
            is_connected: false,
        }
    );

    drop(pub_handle);
    tokio::task::yield_now().await;
    assert_eq!(
        manager.state().await,
        AdhocNetworkState::WifiAwareActive {
            is_publishing: false,
            is_subscribing: true,
            is_connected: false,
        }
    );

    drop(sub_handle);
    tokio::task::yield_now().await;
    assert_eq!(manager.state().await, AdhocNetworkState::None);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_wifi_aware_connection_cancellation() -> anyhow::Result<()> {
    let fake_wifi_aware =
        Arc::new(AsyncMutex::new(wifi_aware::virtual_aware::VirtualWifiAwareMedium::new(1234)));

    let (incoming_tx, _incoming_rx) = tokio::sync::mpsc::channel(1);
    let manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        Some(fake_wifi_aware.clone()),
        None,
        incoming_tx,
    ));
    manager.set_weak_self(Arc::downgrade(&manager));

    let publish_config = wifi_aware::WifiAwarePublishConfig {
        service_name: "test_service".to_string(),
        service_info: vec![1, 2, 3],
        port: Some(1234),
        password: None,
        pairing_config: None,
    };
    let _pub_handle =
        manager.start_wifi_aware_publishing(publish_config, CancellationToken::new()).await?;

    let request = NetworkRequest::WifiAwareDataPathResponder {
        service_name: "test_service".to_string(),
        password: None,
        port: 1234,
    };

    let cancellation_token = CancellationToken::new();
    let cancellation_token_clone = cancellation_token.clone();
    let manager_clone = manager.clone();

    let request_task = tokio::spawn(async move {
        manager_clone.request_network(request, cancellation_token_clone).await
    });

    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;

    cancellation_token.cancel();

    let result = request_task.await?;
    assert!(
        matches!(result, Err(MediumError::OperationCancelled)),
        "Expected Err(OperationCancelled), got {result:?}"
    );

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_wifi_aware_connection_success() -> anyhow::Result<()> {
    let hub = wifi_aware::virtual_aware::VirtualWifiAwareHub::new();

    let pub_device = Arc::new(wifi_aware::virtual_aware::VirtualWifiAwareMedium::new(1));
    hub.register_device(pub_device.clone());

    let sub_device = Arc::new(wifi_aware::virtual_aware::VirtualWifiAwareMedium::new(2));
    hub.register_device(sub_device.clone());

    let (pub_incoming_tx, _pub_incoming_rx) = tokio::sync::mpsc::channel(64);
    let pub_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        Some(Arc::new(AsyncMutex::new((*pub_device).clone()))),
        None,
        pub_incoming_tx,
    ));
    pub_manager.set_weak_self(Arc::downgrade(&pub_manager));

    let (sub_incoming_tx, _sub_incoming_rx) = tokio::sync::mpsc::channel(64);
    let sub_manager = Arc::new(AdhocNetworkManagerImpl::new(
        IOContext::default(),
        None,
        Some(Arc::new(AsyncMutex::new((*sub_device).clone()))),
        None,
        sub_incoming_tx,
    ));
    sub_manager.set_weak_self(Arc::downgrade(&sub_manager));

    let service_name = "test_service".to_string();
    let publish_config = wifi_aware::WifiAwarePublishConfig {
        service_name: service_name.clone(),
        service_info: vec![1, 2, 3],
        port: Some(1234),
        password: None,
        pairing_config: None,
    };
    let _pub_handle =
        pub_manager.start_wifi_aware_publishing(publish_config, CancellationToken::new()).await?;

    let subscribe_config = wifi_aware::WifiAwareSubscribeConfig {
        service_name: service_name.clone(),
        service_info: None,
    };
    let mut sub_handle = sub_manager
        .start_wifi_aware_subscribing(subscribe_config, CancellationToken::new())
        .await?;

    let mut discovered_peers_rx = sub_handle.discovered_peers()?;
    let peer = tokio::select! {
        res = discovered_peers_rx.recv() => res.ok_or_else(|| anyhow::anyhow!("Discovered peers channel closed"))?,
        _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => return Err(anyhow::anyhow!("Timeout waiting for discovery")),
    };

    let pub_request = NetworkRequest::WifiAwareDataPathResponder {
        service_name: service_name.clone(),
        password: None,
        port: 1234,
    };
    let pub_request_token = CancellationToken::new();
    let pub_manager_clone = pub_manager.clone();
    let pub_task = tokio::spawn(async move {
        pub_manager_clone.request_network(pub_request, pub_request_token).await
    });

    let sub_request = NetworkRequest::WifiAwareDataPathInitiator {
        peer_handle: peer,
        service_name: service_name.clone(),
        password: None,
        port: 1234,
    };
    let sub_handle_net = sub_manager.request_network(sub_request, CancellationToken::new()).await?;
    let pub_handle_net = pub_task.await??;

    assert_eq!(pub_handle_net.medium(), crate::medium::ConnectionMedium::WifiAware);
    assert_eq!(sub_handle_net.medium(), crate::medium::ConnectionMedium::WifiAware);

    let pub_net_info = pub_handle_net.network().lock().await.network_info();
    let sub_net_info = sub_handle_net.network().lock().await.network_info();

    assert_eq!(pub_net_info.network_type, NetworkType::WifiAware);
    assert_eq!(sub_net_info.network_type, NetworkType::WifiAware);

    assert_eq!(pub_net_info.ip_address, pub_device.local_ip());
    assert_eq!(sub_net_info.ip_address, sub_device.local_ip());

    Ok(())
}

#[test]
fn test_adhoc_wifi_credentials_debug_redacts_passwords() {
    let wfd_creds = AdhocWifiCredentials::WifiDirect {
        ssid: "test_ssid".to_string(),
        password: "super_secret_wifi_password".to_string(),
        frequency: 5180,
    };
    let debug_str = format!("{wfd_creds:?}");
    assert!(!debug_str.contains("super_secret_wifi_password"));
    assert!(debug_str.contains("[REDACTED]"));
    assert!(debug_str.contains("test_ssid"));

    let aware_creds = AdhocWifiCredentials::WifiAware {
        service_name: "test_service".to_string(),
        password: Some("super_secret_aware_password".to_string()),
        port: 1234,
    };
    let aware_debug_str = format!("{aware_creds:?}");
    assert!(!aware_debug_str.contains("super_secret_aware_password"));
    assert!(aware_debug_str.contains("[REDACTED]"));
    assert!(aware_debug_str.contains("test_service"));

    let aware_creds_no_pwd = AdhocWifiCredentials::WifiAware {
        service_name: "test_service".to_string(),
        password: None,
        port: 1234,
    };
    let aware_no_pwd_str = format!("{aware_creds_no_pwd:?}");
    assert!(aware_no_pwd_str.contains("None"));
    assert!(!aware_no_pwd_str.contains("[REDACTED]"));
}

#[test]
fn test_network_request_debug_redacts_passwords() {
    let req = NetworkRequest::WifiDirectHost {
        ssid: "test_host".to_string(),
        password: "super_secret_host_password".to_string(),
        frequency: Some(2412),
    };
    let debug_str = format!("{req:?}");
    assert!(!debug_str.contains("super_secret_host_password"));
    assert!(debug_str.contains("[REDACTED]"));

    let client_req = NetworkRequest::WifiDirectClient {
        ssid: "test_client".to_string(),
        password: "super_secret_client_password".to_string(),
        frequency: 5180,
    };
    let client_debug_str = format!("{client_req:?}");
    assert!(!client_debug_str.contains("super_secret_client_password"));
    assert!(client_debug_str.contains("[REDACTED]"));
}
