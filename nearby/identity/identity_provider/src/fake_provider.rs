// Copyright 2025 Google LLC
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

use crate::api::{IdentityProvider, IdentityProviderError, IdentityProviderEvent};
use async_trait::async_trait;
use credential_proto::proto::DiscoveryCredential;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use unified_protocol_common::VisibilityScope;

type SignerFn = dyn Fn(i64, &[u8]) -> Result<Vec<u8>, IdentityProviderError> + Send + Sync;

/// A fake implementation of `IdentityProvider` for testing purposes.
#[derive(Default, Clone)]
pub struct FakeIdentityProvider {
    event_sender: Arc<Mutex<Option<mpsc::Sender<IdentityProviderEvent>>>>,
    local_credentials: Arc<Mutex<HashMap<VisibilityScope, Vec<DiscoveryCredential>>>>,
    signer: Arc<Mutex<Option<Box<SignerFn>>>>,
}

impl FakeIdentityProvider {
    /// Creates a new `FakeIdentityProvider`.
    pub fn new() -> Self {
        Default::default()
    }

    /// Sets the signer function to use when `sign` is called.
    #[allow(clippy::unwrap_used)]
    pub fn set_signer<F>(&self, signer: F)
    where
        F: Fn(i64, &[u8]) -> Result<Vec<u8>, IdentityProviderError> + Send + Sync + 'static,
    {
        *self.signer.lock().unwrap() = Some(Box::new(signer));
    }

    /// Injects remote credentials into the identity manager by sending a `RemoteCredentialsSynced` event.
    #[allow(clippy::unwrap_used)]
    pub async fn inject_remote_credentials(&self, remote_credentials: Vec<DiscoveryCredential>) {
        let sender = self.event_sender.lock().unwrap().clone();
        if let Some(sender) = sender {
            let _ = sender
                .send(IdentityProviderEvent::RemoteCredentialsSynced { remote_credentials })
                .await;
        }
    }

    /// Retrieves the local credentials that were last sent to this provider.
    #[allow(clippy::unwrap_used)]
    pub fn get_local_credentials(&self) -> HashMap<VisibilityScope, Vec<DiscoveryCredential>> {
        self.local_credentials.lock().unwrap().clone()
    }

    /// Exposes the internal Arc for local credentials to allow tests to capture it without cycles.
    pub fn local_credentials_arc(
        &self,
    ) -> Arc<Mutex<HashMap<VisibilityScope, Vec<DiscoveryCredential>>>> {
        self.local_credentials.clone()
    }

    /// Injects a rotate credentials request into the identity manager by sending a `RotateCredentials` event.
    #[allow(clippy::unwrap_used)]
    pub async fn inject_rotate_credentials_event(&self, visibility_scope: VisibilityScope) {
        let sender = self.event_sender.lock().unwrap().clone();
        if let Some(sender) = sender {
            let _ = sender.send(IdentityProviderEvent::RotateCredentials(visibility_scope)).await;
        }
    }
}

#[async_trait]
impl IdentityProvider for FakeIdentityProvider {
    #[allow(clippy::unwrap_used)]
    async fn on_provider_registered(&mut self, event_sender: mpsc::Sender<IdentityProviderEvent>) {
        *self.event_sender.lock().unwrap() = Some(event_sender);
    }

    #[allow(clippy::unwrap_used)]
    fn sign(&self, credential_id: i64, data: &[u8]) -> Result<Vec<u8>, IdentityProviderError> {
        log::info!(
            "FakeIdentityProvider::sign: credential_id={}, data_len={}",
            credential_id,
            data.len()
        );
        if let Some(signer) = self.signer.lock().unwrap().as_ref() {
            log::info!("FakeIdentityProvider::sign: calling custom signer");
            signer(credential_id, data)
        } else {
            log::warn!("FakeIdentityProvider::sign: no custom signer set, returning SignFailure");
            Err(IdentityProviderError::SignFailure)
        }
    }

    #[allow(clippy::unwrap_used)]
    async fn update_local_discovery_credentials(
        &self,
        local_discovery_credentials: HashMap<VisibilityScope, Vec<DiscoveryCredential>>,
    ) -> Result<Vec<DiscoveryCredential>, IdentityProviderError> {
        let flat_creds: Vec<_> = local_discovery_credentials.values().flatten().cloned().collect();
        *self.local_credentials.lock().unwrap() = local_discovery_credentials;
        Ok(flat_creds)
    }
}
