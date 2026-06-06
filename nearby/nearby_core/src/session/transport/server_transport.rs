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

use super::ServerPeerTransport;
use crate::api::DeviceToDeviceError;
use crate::discovery::DeviceUniqueId;
use crate::medium::{ConnectionMedium, ServerSocket};
use crate::session::transport::control::ControlChannel;
use async_trait::async_trait;
use std::sync::Arc;

pub(crate) enum IncomingPeerConnection {
    Http3(Box<dyn http3::v2::PeerConnection>),
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    Coap(Box<dyn up_coap::PeerConnection>),
}

pub(crate) struct PeerConnectionEvent {
    pub device_unique_id: DeviceUniqueId,
    pub medium: ConnectionMedium,
    pub connection: IncomingPeerConnection,
    // TODO: server should also know the service id beside device_unique_id.
}

pub(crate) struct PeerTransportServerImpl {
    pub(crate) http3_peer_connection: Option<Box<dyn http3::v2::PeerConnection>>,
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    pub(crate) coap_peer_connection: Option<Box<dyn up_coap::PeerConnection>>,
}

impl PeerTransportServerImpl {
    pub(crate) fn new() -> Self {
        Self {
            http3_peer_connection: None,
            #[cfg(not(any(feature = "blaze", feature = "soong")))]
            coap_peer_connection: None,
        }
    }
}

#[async_trait]
impl ServerPeerTransport for PeerTransportServerImpl {
    /// Returns the unique ID of the connected peer.
    fn device_unique_id(&self) -> DeviceUniqueId {
        todo!()
    }

    /// Exposes the control channel.
    fn control_channel(&mut self) -> Result<ControlChannel, DeviceToDeviceError> {
        todo!()
    }
}
