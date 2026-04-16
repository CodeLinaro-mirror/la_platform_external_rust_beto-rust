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

use async_trait::async_trait;
use ip_network::api::{
    NetworkApi, NetworkCapabilities, NetworkError, NetworkHandle, NetworkInfo, NetworkLibError,
    NetworkRequest, NetworkState,
};
use tokio::sync::watch;

// Fake NetworkHandle implementation for testing
#[derive(Debug, Clone)]
pub(crate) struct FakeNetworkHandle {
    state_sender: watch::Sender<NetworkState>,
    state_receiver: watch::Receiver<NetworkState>,
}

impl Default for FakeNetworkHandle {
    fn default() -> Self {
        let (state_sender, state_receiver) = watch::channel(NetworkState::Unavailable);
        Self { state_sender, state_receiver }
    }
}

impl FakeNetworkHandle {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl NetworkHandle for FakeNetworkHandle {
    fn state(&mut self) -> Result<watch::Receiver<NetworkState>, NetworkError> {
        Ok(self.state_receiver.clone())
    }

    fn get_capabilities(&self) -> Option<NetworkCapabilities> {
        Some(NetworkCapabilities::default())
    }

    fn get_network_info(&self) -> Option<NetworkInfo> {
        Some(NetworkInfo::default())
    }

    fn bind_socket(&self, _fd: i32) -> Result<(), NetworkError> {
        Ok(())
    }

    async fn stop(self: Box<Self>) -> Result<(), NetworkError> {
        Ok(())
    }
}

// Fake NetworkApi implementation for testing
#[derive(Debug, Clone, Default)]
pub(crate) struct FakeNetworkApi;

impl FakeNetworkApi {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl NetworkApi for FakeNetworkApi {
    fn get() -> Result<Self, NetworkLibError>
    where
        Self: Sized,
    {
        Ok(FakeNetworkApi)
    }

    async fn request_network(
        &self,
        _request: NetworkRequest,
    ) -> Result<Box<dyn NetworkHandle>, NetworkError> {
        Ok(Box::new(FakeNetworkHandle::new()))
    }
}
