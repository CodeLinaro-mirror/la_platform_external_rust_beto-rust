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

use super::{ClientPeerTransport, PeerConnectionEvent, TransportFactory};
use crate::api::DeviceToDeviceError;
use crate::discovery::DeviceUniqueId;
use crate::medium::ServerSocket;
use async_trait::async_trait;
use std::sync::Arc;

pub(crate) struct TransportFactoryImpl {
    //  server side factory state
    #[allow(unused)]
    http3_server: Option<Arc<dyn http3::v2::Http3Server>>,
    #[allow(unused)]
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    coap_server: Option<Arc<dyn up_coap::CoapServer>>,
}

impl TransportFactoryImpl {
    pub(crate) fn new() -> Self {
        Self {
            http3_server: None,
            #[cfg(not(any(feature = "blaze", feature = "soong")))]
            coap_server: None,
        }
    }
}

#[async_trait]
impl TransportFactory for TransportFactoryImpl {
    async fn create_peer_transport_client(
        &self,
        _device_unique_id: DeviceUniqueId,
        _client_socket: crate::session::data_link::ClientSocket,
    ) -> Result<Box<dyn ClientPeerTransport>, DeviceToDeviceError> {
        todo!()
    }

    async fn setup_transport_server(
        &self,
        _server_sockets: Vec<ServerSocket>,
    ) -> Result<(), DeviceToDeviceError> {
        todo!()
    }
    async fn next_server_peer_connection_event(&self) -> Option<PeerConnectionEvent> {
        todo!()
    }
}
