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

#![allow(dead_code)]
#![allow(unused_variables)]

use crate::api::{
    AuthenticationResult, DeviceToDeviceError, HighBandwidthClientSession, OptimizationProfile,
    ServerAuthenticationResult, ServiceId as ServiceIdV2, SessionConfig, SmallMessageClientSession,
};
use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::session::data_link::{DataLinkFactory, DeviceDataLink};
use crate::session::transport::{ClientPeerTransport, ServerPeerTransport, TransportFactory};
use crate::session::{ClientSessionManager, ServerSessionManager};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

#[allow(clippy::type_complexity)]
struct DeviceSession {
    data_link: Option<Arc<dyn DeviceDataLink>>,
    peer_transport_client: Mutex<Option<Arc<Mutex<Box<dyn ClientPeerTransport>>>>>,
    peer_transport_server: Mutex<Option<Arc<Mutex<Box<dyn ServerPeerTransport>>>>>,
}

pub(crate) struct SessionManagerImpl {
    data_link_factory: Arc<dyn DataLinkFactory>,
    transport_factory: Arc<dyn TransportFactory>,
    medium_manager: Arc<dyn crate::medium::MediumManager>,
    active_sessions: Mutex<HashMap<DeviceUniqueId, Arc<DeviceSession>>>,
}

impl SessionManagerImpl {
    pub(super) fn new(
        data_link_factory: Arc<dyn DataLinkFactory>,
        transport_factory: Arc<dyn TransportFactory>,
        medium_manager: Arc<dyn crate::medium::MediumManager>,
    ) -> Self {
        Self {
            data_link_factory,
            transport_factory,
            medium_manager,
            active_sessions: Mutex::new(HashMap::new()),
        }
    }
}

/// Implementation of `ClientSessionManager` providing outgoing session establishment.
#[async_trait]
impl ClientSessionManager for SessionManagerImpl {
    /// Initiates a secure small-message session to a remote device for a specific service.
    async fn create_small_message_session(
        &self,
        _service_id: ServiceIdV2,
        _device_unique_id: DeviceUniqueId,
        _identity_handle: Option<IdentityHandle>,
        _session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn SmallMessageClientSession>>, DeviceToDeviceError> {
        todo!()
    }

    /// Initiates a secure high-bandwidth session to a remote device for bulk data transfer.
    async fn create_high_bandwidth_session(
        &self,
        _service_id: ServiceIdV2,
        _device_unique_id: DeviceUniqueId,
        _identity_handle: Option<IdentityHandle>,
        _optimization_profile: OptimizationProfile,
        _session_config: SessionConfig,
    ) -> Result<AuthenticationResult<Box<dyn HighBandwidthClientSession>>, DeviceToDeviceError>
    {
        todo!()
    }
}

/// Implementation of `ServerSessionManager` handling incoming session requests and listeners.
#[async_trait]
impl ServerSessionManager for SessionManagerImpl {
    /// Asynchronously waits for and yields the next incoming authenticated server session.
    async fn next_server_session(
        &self,
        _service_id: ServiceIdV2,
    ) -> Option<ServerAuthenticationResult> {
        todo!()
    }

    /// Sets up listening on the medium manager's sockets to handle new transports and incoming connections.
    async fn listen_server_sockets(&self) {
        // TODO: need to listen on sockets from medium manager,
        // create server transport and update connection info for incoming data link
        todo!()
    }
}
