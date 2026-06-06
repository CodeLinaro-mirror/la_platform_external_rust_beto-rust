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

#![allow(dead_code, unused_imports)]
pub(crate) mod client_transport;
pub(crate) use factory::TransportFactoryImpl;
pub(crate) mod control;
pub(crate) mod factory;
pub(crate) mod server_transport;

pub(crate) use client_transport::{ActiveClient, PeerTransportClientImpl};
pub(crate) use server_transport::{
    IncomingPeerConnection, PeerConnectionEvent, PeerTransportServerImpl,
};

use crate::api::DeviceToDeviceError;
use crate::discovery::DeviceUniqueId;
use crate::medium::ServerSocket;
use async_trait::async_trait;

/// Factory for establishing client and server peer transport layers over physical or logical mediums.
#[async_trait]
pub(super) trait TransportFactory: Send + Sync {
    /// Creates a client-side peer transport over a specific medium to a target device.
    async fn create_peer_transport_client(
        &self,
        device_unique_id: DeviceUniqueId,
        client_socket: crate::session::data_link::ClientSocket,
    ) -> Result<Box<dyn ClientPeerTransport>, DeviceToDeviceError>;

    /// Sets up and binds transport server listeners for incoming connections on the given server sockets.
    async fn setup_transport_server(
        &self,
        server_sockets: Vec<ServerSocket>,
    ) -> Result<(), DeviceToDeviceError>;

    /// Yields the next server-side peer connection event across any supported medium or server socket.
    async fn next_server_peer_connection_event(&self) -> Option<PeerConnectionEvent>;
}

/// Interface representing a connected client peer transport session supporting request transmission and socket upgrades.
#[async_trait]
pub(super) trait ClientPeerTransport: Send + Sync {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId;

    /// Exposes the control channel for managing the transport connection.
    fn control_channel(&mut self) -> Result<control::ControlChannel, DeviceToDeviceError>;

    /// Updates the active transport underlying socket (used for bandwidth upgrade or downgrade).
    async fn update_with_new_socket(
        &mut self,
        socket: crate::session::data_link::ClientSocket,
    ) -> Result<(), DeviceToDeviceError>;

    /// Sends a CoAP request message to the peer.
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn send_coap_request(
        &self,
        request: crate::api::CoapRequest,
    ) -> Result<crate::api::CoapResponse, DeviceToDeviceError>;

    /// Sends an HTTP request message to the peer.
    async fn send_http_request(
        &self,
        request: crate::api::HttpRequest,
    ) -> Result<crate::api::HttpResponse, DeviceToDeviceError>;

    /// Closes the active peer transport session.
    async fn close(self);
}

/// Interface representing an incoming server peer transport connection from a target device.
#[async_trait]
pub(crate) trait ServerPeerTransport: Send + Sync {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId;

    /// Exposes the control channel for managing the transport connection.
    fn control_channel(&mut self) -> Result<control::ControlChannel, DeviceToDeviceError>;
}
