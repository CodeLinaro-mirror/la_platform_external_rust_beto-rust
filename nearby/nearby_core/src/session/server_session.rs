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

use crate::api::{DeviceInfo, ServerSession, ServerSessionEvent, Session, VisibilityScope};
use crate::session::transport::server_transport::PeerTransportServerImpl as PeerTransportServer;
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(crate) struct ServerSessionImpl {
    pub(crate) peer_transport_server: Arc<Mutex<PeerTransportServer>>,
}

impl Session for ServerSessionImpl {}

#[async_trait]
impl ServerSession for ServerSessionImpl {
    fn box_clone(&self) -> Box<dyn ServerSession> {
        todo!()
    }

    fn client_session_id(&self) -> &crate::api::ClientSessionId {
        todo!()
    }

    // TODO: need to get the device info for the server session:
    // - identity based device id and info from certificate (secure metadata)
    // - Stable session id comes from control message
    fn device(&self) -> &DeviceInfo {
        todo!()
    }

    // TODO: how to know visibility scope on server side?
    fn visibility_scope(&self) -> VisibilityScope {
        todo!()
    }

    async fn server_session_event(&self) -> Option<ServerSessionEvent> {
        todo!()
    }
}
