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

#![allow(missing_docs)]
mod security_context;

use crate::*;
use coap::server::TransportRequestSender;
use log::*;
pub(crate) use security_context::*;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::mpsc::Sender;
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

/// Errors specific to the internal OSCORE operations.
#[allow(dead_code)]
#[derive(Debug)]
pub enum OscoreError {
    ProtectionFailed(String),
    Io(std::io::Error),
    UnexpectedSender(SocketAddr),
    MissingSenderAddr,
    ContextNotFound,
    DecryptionFailure,
}

pub(crate) struct OscoreLayer {
    pub(crate) transport: Box<dyn Transport>,
    pub(crate) security_context: AsyncMutex<Option<SecurityContext>>,
    pub(crate) auth: TlsAuth,
    pub(crate) role: Role,
    pub(crate) event_sender: Sender<CoapEvent>,
    pub(crate) uuid: Uuid,
    pub(crate) id_req_sender_map: Option<Arc<AsyncMutex<HashMap<Uuid, TransportRequestSender>>>>,
}

impl OscoreLayer {
    /// Creates a new `OscoreLayer`.
    pub fn new(
        transport: Box<dyn Transport>,
        role: Role,
        event_sender: Sender<CoapEvent>,
        uuid: Uuid,
        id_req_sender_map: Option<Arc<AsyncMutex<HashMap<Uuid, TransportRequestSender>>>>,
    ) -> Self {
        Self {
            transport,
            security_context: AsyncMutex::new(None),
            auth: TlsAuth::new(),
            role,
            event_sender,
            uuid,
            id_req_sender_map,
        }
    }

    /// Check if the transport has been authenticated
    pub fn is_authenticated_or_not_required(&self) -> bool {
        true
    }

    /// Check the role
    pub fn is_client(&self) -> bool {
        match self.role {
            Role::UdpClient => true,
            Role::UdpServer => false,
            Role::L2capClient => true,
            Role::L2capServer => false,
        }
    }

    pub async fn update_security_context(&self, security_context: Option<SecurityContext>) {
        let mut sc = self.security_context.lock().await;
        *sc = security_context;
    }

    /// Do authentication
    pub async fn do_auth(&self) -> Result<(), String> {
        while !self.is_authenticated_or_not_required() {
            let incoming = self.transport.recv().await.map_err(|e| e.to_string())?;
            if !incoming.is_empty() {
                self.auth.push_network_data(&incoming);
                self.auth.step();
            }

            if self.auth.get_oscore_context().is_none() && self.auth.is_handshake_done() {
                let security_context = self.auth.derive_oscore_context(self.is_client());
                if security_context.is_some() {
                    self.update_security_context(security_context).await;
                    debug!("transport is authenticated");
                    return Ok(());
                }
            }

            let outgoing = self.auth.pull_network_data();
            if !outgoing.is_empty() {
                let _ = self.transport.send(&outgoing).await.map_err(|e| e.to_string())?;
            }
        }
        Ok(())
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
    ) -> Result<Vec<u8>, OscoreError> {
        sec_ctx.encrypt(input)
    }

    // Internal helper to unwrap a CoAP Packet with OSCORE and decrypt it
    pub async fn unwrap_packet(
        &self,
        sec_ctx: &SecurityContext,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, OscoreError> {
        sec_ctx.decrypt(input, output)
    }

    pub async fn update_req_sender(
        &self,
        req_sender: TransportRequestSender,
    ) -> Result<(), String> {
        if let Some(map) = &self.id_req_sender_map {
            let uuid = self.uuid;
            trace!("adding [{uuid}, request_sender].");
            match map.lock().await.insert(uuid, req_sender) {
                Some(_) => Err(format!("there is an existing key {uuid}")),
                None => Ok(()),
            }
        } else {
            Err("id_req_sender_map is None".to_string())
        }
    }
}
