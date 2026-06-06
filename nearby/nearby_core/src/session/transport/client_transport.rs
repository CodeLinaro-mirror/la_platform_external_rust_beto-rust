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

use super::{ClientPeerTransport, TransportFactory};
use crate::api::DeviceToDeviceError;
use crate::discovery::DeviceUniqueId;
use crate::session::transport::control::ControlChannel;
use async_trait::async_trait;
use std::sync::Arc;

pub(crate) struct ClientTransportFactoryImpl {
    // Ideally this will hold any client-side shared resources
}

#[async_trait]
impl TransportFactory for ClientTransportFactoryImpl {
    async fn create_peer_transport_client(
        &self,
        _device_unique_id: DeviceUniqueId,
        _socket: crate::session::data_link::ClientSocket,
    ) -> Result<Box<dyn ClientPeerTransport>, DeviceToDeviceError> {
        todo!()
    }

    async fn setup_transport_server(
        &self,
        _server_sockets: Vec<crate::medium::ServerSocket>,
    ) -> Result<(), DeviceToDeviceError> {
        todo!()
    }

    async fn next_server_peer_connection_event(
        &self,
    ) -> Option<crate::session::transport::server_transport::PeerConnectionEvent> {
        todo!()
    }
}

pub(crate) enum ActiveClient {
    Http3(Arc<dyn http3::v2::Http3Client>),
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    Coap(Arc<dyn up_coap::CoapClient>),
}

pub(crate) struct PeerTransportClientImpl {
    pub(crate) http3_client: Option<Arc<dyn http3::v2::Http3Client>>,
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    pub(crate) coap_client: Option<Arc<dyn up_coap::CoapClient>>,

    pub(crate) active_client: Option<ActiveClient>,
}

#[async_trait]
impl ClientPeerTransport for PeerTransportClientImpl {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId {
        todo!()
    }

    /// Exposes the control channel.
    fn control_channel(&mut self) -> Result<ControlChannel, DeviceToDeviceError> {
        todo!()
    }

    async fn update_with_new_socket(
        &mut self,
        _socket: crate::session::data_link::ClientSocket,
    ) -> Result<(), DeviceToDeviceError> {
        // TODO: According to the new socket, create the new transport client inside if needed
        // and update self.active_client to the newly created one.
        todo!()
    }

    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn send_coap_request(
        &self,
        _request: crate::api::CoapRequest,
    ) -> Result<crate::api::CoapResponse, DeviceToDeviceError> {
        todo!()
    }

    async fn send_http_request(
        &self,
        _request: crate::api::HttpRequest,
    ) -> Result<crate::api::HttpResponse, DeviceToDeviceError> {
        todo!()
    }

    /// Closes the transport.
    async fn close(self) {
        todo!()
    }
}
