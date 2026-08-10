// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::ControlChannel;
use async_trait::async_trait;
use std::sync::Arc;

/// Broadcast information exchanged between peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroadcastInfo {
    /// The profile this broadcast is associated with.
    pub profile_id: i64,
    /// Encoded broadcast data, as it would appear on a discovery medium.
    pub broadcast_payload: Vec<u8>,
}

/// Interface for requesting broadcast session synchronization with a peer.
#[async_trait]
pub trait BroadcastRequester: Send + Sync {
    /// Sends a BroadcastRequest and awaits a BroadcastResponse.
    async fn request_broadcasts(
        &self,
        broadcast_info: Vec<BroadcastInfo>,
    ) -> Result<Vec<BroadcastInfo>, std::io::Error>;
}

/// Event received by the responder when a peer requests broadcast information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BroadcastResponderEvent {
    /// Peer requested broadcast synchronization.
    BroadcastRequested {
        request_id: u64,
        /// Broadcast info provided by the peer in their request.
        peer_broadcasts: Vec<BroadcastInfo>,
    },
}

/// Interface for responding to broadcast information requests from a peer.
#[async_trait]
pub trait BroadcastResponder: Send + Sync {
    /// Awaits the next broadcast request event from the peer.
    async fn next_broadcast_request(&self) -> Option<BroadcastResponderEvent>;

    /// Responds to the active broadcast request with our own broadcast information.
    async fn respond_to_broadcast_request(
        &self,
        request_id: u64,
        our_broadcasts: Vec<BroadcastInfo>,
    ) -> Result<(), std::io::Error>;
}

/// Implementation of BroadcastRequester operating over a ControlChannel.
pub struct BroadcastRequesterImpl {
    control_channel: Arc<ControlChannel>,
}

impl BroadcastRequesterImpl {
    pub fn new(control_channel: Arc<ControlChannel>) -> Self {
        Self { control_channel }
    }
}

#[async_trait]
impl BroadcastRequester for BroadcastRequesterImpl {
    async fn request_broadcasts(
        &self,
        _broadcast_info: Vec<BroadcastInfo>,
    ) -> Result<Vec<BroadcastInfo>, std::io::Error> {
        Ok(vec![])
    }
}
