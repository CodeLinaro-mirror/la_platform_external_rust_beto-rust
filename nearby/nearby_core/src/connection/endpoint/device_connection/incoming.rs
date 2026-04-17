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

pub(in crate::connection::endpoint) mod device_link;

use crate::connection::endpoint::adhoc_network::AdhocNetworkManager;
use crate::connection::endpoint::protocol::SignalingChannel;
use crate::medium::{ConnectionMedium, MediumManager};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::{watch, Mutex as AsyncMutex};

#[allow(unused)]
#[async_trait]
pub(in crate::connection::endpoint) trait IncomingDeviceLink:
    Send + Sync + 'static
{
    fn new(
        medium_manager: Arc<dyn MediumManager>,
        adhoc_network_manager: Arc<AsyncMutex<AdhocNetworkManager>>,
        migration_lock: Arc<AsyncMutex<()>>,
    ) -> Self;

    /// Binds a signaling channel to this link, allowing it to handle incoming upgrade requests.
    async fn bind_signaling_channel(
        &mut self,
        connection_medium: ConnectionMedium,
        signaling_channel: Arc<AsyncMutex<Box<dyn SignalingChannel>>>,
    );

    /// Returns a receiver for the current state of the incoming link.
    fn state_receiver(&self) -> watch::Receiver<IncomingDeviceLinkState>;

    /// Explicitly disconnects the link.
    async fn disconnect(&mut self);
}

#[allow(unused)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::connection::endpoint) enum IncomingDeviceLinkState {
    /// No active incoming connection or negotiation.
    #[default]
    Inactive,
    /// An initial connection has been established (e.g., via a broadcast-associated server).
    Connected { medium: ConnectionMedium },
}
