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
use crate::connection::endpoint::tests::fakes::FakeCommunicationProtocolImpl;
use crate::fakes::medium::{FakeMediumManager, FakeNetwork};
use crate::medium::{Network, NetworkHostConfig, NetworkInfo, NetworkRole, NetworkType};
use async_trait::async_trait;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

#[derive(Debug)]
struct GatedNetwork {
    info: NetworkInfo,
    teardown_start_tx: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    teardown_allowed_rx: Arc<AsyncMutex<Option<oneshot::Receiver<()>>>>,
}

#[async_trait]
impl Network for GatedNetwork {
    fn network_info(&self) -> NetworkInfo {
        self.info.clone()
    }
    async fn teardown(&mut self) {
        if let Some(tx) = self.teardown_start_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let mut rx_lock = self.teardown_allowed_rx.lock().await;
        if let Some(rx) = rx_lock.take() {
            let _ = rx.await;
        }
    }
}

#[tokio::test]
async fn test_request_network_blocks_during_teardown() {
    let fake_medium_manager = FakeMediumManager::new();
    let (start_tx, start_rx) = oneshot::channel();
    let (allow_tx, allow_rx) = oneshot::channel();

    let network = GatedNetwork {
        info: NetworkInfo {
            network_type: NetworkType::WifiDirect,
            network_role: NetworkRole::Host,
            ip_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
        },
        teardown_start_tx: Arc::new(Mutex::new(Some(start_tx))),
        teardown_allowed_rx: Arc::new(AsyncMutex::new(Some(allow_rx))),
    };

    fake_medium_manager.set_host_network_result(Ok(Box::new(network)));
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        Arc::new(fake_medium_manager.clone()),
        protocol_impl.clone(),
    )));

    let request = NetworkRequest::Host(NetworkHostConfig::WifiDirect {
        ssid: "test".to_string(),
        password: "test".to_string(),
        frequency: None,
    });

    let cancellation_token = CancellationToken::new();
    let handle = AdhocNetworkManager::request_network(
        manager.clone(),
        request.clone(),
        cancellation_token.clone(),
    )
    .await
    .unwrap();

    // Spawn task to drop the handle
    tokio::spawn(async move {
        drop(handle);
    });

    // Wait for teardown to start
    start_rx.await.unwrap();

    // Now try to request network again. It should block because the manager lock is held during teardown.
    let manager_clone = manager.clone();
    let request_clone = request.clone();
    let cancellation_token_clone = cancellation_token.clone();

    let mut request_future = Box::pin(AdhocNetworkManager::request_network(
        manager_clone,
        request_clone,
        cancellation_token_clone,
    ));

    // Verify that the request is pending (blocked by lock)
    tokio::select! {
        _ = &mut request_future => panic!("request_network should be blocked during teardown"),
        _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
    }

    // Allow teardown to complete
    let next_network = FakeNetwork::new(NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Host,
        ip_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
    });
    fake_medium_manager.set_host_network_result(Ok(Box::new(next_network)));
    allow_tx.send(()).unwrap();

    // Now the request should succeed
    let _new_handle = request_future.await.expect("Should succeed after teardown");
}

#[tokio::test]
async fn test_request_and_release_network() {
    let fake_medium_manager = FakeMediumManager::new();
    let network = FakeNetwork::new(NetworkInfo {
        network_type: NetworkType::WifiDirect,
        network_role: NetworkRole::Host,
        ip_address: IpAddr::V4(Ipv4Addr::LOCALHOST),
    });
    fake_medium_manager.set_host_network_result(Ok(Box::new(network.clone())));
    let protocol_impl = Arc::new(FakeCommunicationProtocolImpl::new());
    let manager = Arc::new(AsyncMutex::new(AdhocNetworkManager::new(
        Arc::new(fake_medium_manager),
        protocol_impl.clone(),
    )));

    let request = NetworkRequest::Host(NetworkHostConfig::WifiDirect {
        ssid: "test".to_string(),
        password: "test".to_string(),
        frequency: None,
    });

    let cancellation_token = CancellationToken::new();
    let handle1 = AdhocNetworkManager::request_network(
        manager.clone(),
        request.clone(),
        cancellation_token.clone(),
    )
    .await
    .unwrap();

    let handle2 = AdhocNetworkManager::request_existing_network(manager.clone())
        .await
        .expect("Should return existing network");

    // Try to request again should fail
    let result =
        AdhocNetworkManager::request_network(manager.clone(), request, cancellation_token).await;
    assert!(result.is_err());

    drop(handle1);
    // Wait a bit for the background task to run
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!network.is_teardown_called());

    drop(handle2);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(AdhocNetworkManager::request_existing_network(manager.clone()).await.is_none());
    assert!(network.is_teardown_called());
}
