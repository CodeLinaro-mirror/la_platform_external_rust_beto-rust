// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![allow(missing_docs)]
mod security_context;

use crate::transport::Transport;
use coap::server::TransportRequestSender;
pub(crate) use security_context::*;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// Errors specific to the internal transport adapter operations.
#[allow(dead_code)]
#[derive(Debug)]
pub enum TransportAdapterError {
    ProtectionFailed(String),
    Io(std::io::Error),
    UnexpectedSender(SocketAddr),
    MissingSenderAddr,
    ContextNotFound,
    DecryptionFailure,
}

pub(crate) struct CoapTransportAdapter {
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) security_context: AsyncMutex<Option<SecurityContext>>,
    pub(crate) on_connected: Option<tokio::sync::oneshot::Sender<TransportRequestSender>>,
    pub(crate) cancellation_token: CancellationToken,
}

impl CoapTransportAdapter {
    /// Creates a `CoapTransportAdapter`.
    pub fn new(transport: Arc<dyn Transport>, cancellation_token: CancellationToken) -> Self {
        Self {
            transport,
            security_context: AsyncMutex::new(None),
            on_connected: None,
            cancellation_token,
        }
    }

    /// Get security context
    pub async fn get_security_context(&self) -> Option<SecurityContext> {
        self.security_context.lock().await.clone()
    }

    // Internal helper to wrap a CoAP packet with OSCORE and encrypt it
    pub async fn wrap_packet(
        &self,
        sec_ctx: &SecurityContext,
        input: &[u8],
    ) -> Result<Vec<u8>, TransportAdapterError> {
        sec_ctx.encrypt(input)
    }

    // Internal helper to unwrap a CoAP Packet with OSCORE and decrypt it
    pub async fn unwrap_packet(
        &self,
        sec_ctx: &SecurityContext,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, TransportAdapterError> {
        sec_ctx.decrypt(input, output)
    }
}
