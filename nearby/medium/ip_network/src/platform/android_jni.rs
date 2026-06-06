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
// limitations under the License.
//
//

use crate::api::{NetworkApi, NetworkError, NetworkHandle, NetworkLibError, NetworkState};
use async_trait::async_trait;
use tokio::sync::watch;

/// A dummy implementation of `NetworkApi` for JNI.
pub struct JniNetwork;

#[async_trait]
impl NetworkApi for JniNetwork {
    fn get() -> Result<Self, NetworkLibError> {
        Ok(Self)
    }

    async fn request_network(
        &self,
        _request: crate::api::NetworkRequest,
    ) -> Result<Box<dyn NetworkHandle>, NetworkError> {
        Ok(Box::new(DummyNetworkHandle))
    }
}

/// A dummy implementation of `NetworkHandle` for JNI.
#[derive(Debug)]
struct DummyNetworkHandle;
#[async_trait]
impl NetworkHandle for DummyNetworkHandle {
    fn state(&mut self) -> Result<watch::Receiver<NetworkState>, NetworkError> {
        let (_, rx) = watch::channel(NetworkState::Unavailable);
        Ok(rx)
    }
    fn get_capabilities(&self) -> Option<crate::api::NetworkCapabilities> {
        None
    }
    fn get_network_info(&self) -> Option<crate::api::NetworkInfo> {
        None
    }
    fn bind_socket(&self, _socket_fd: i32) -> Result<(), NetworkError> {
        Err(NetworkError::OperationFailed("Not implemented".to_string()))
    }
    async fn stop(self: Box<Self>) -> Result<(), NetworkError> {
        Ok(())
    }
}
