// Copyright 2025 Google LLC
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

use crate::identity_adapter::RustIdentityProviderAdapter;
use crate::identity_types::{
    IdentityProviderEventSenderFfi, IdentityProviderFfi, IdentityUpdateHandleFfi,
    LocalDiscoveryCredentialSetFfi,
};
use crate::types::BetoCoreErrorFfi;
use identity_provider::api::IdentityProvider;
use std::sync::{Arc, Mutex};

struct MockIdentityProviderFfi {
    registered_called: Arc<Mutex<bool>>,
    sign_called: Arc<Mutex<bool>>,
    update_creds_called: Arc<Mutex<bool>>,
}

impl MockIdentityProviderFfi {
    fn new() -> Self {
        Self {
            registered_called: Arc::new(Mutex::new(false)),
            sign_called: Arc::new(Mutex::new(false)),
            update_creds_called: Arc::new(Mutex::new(false)),
        }
    }
}

impl IdentityProviderFfi for MockIdentityProviderFfi {
    fn on_provider_registered(
        &self,
        _event_sender: std::sync::Arc<IdentityProviderEventSenderFfi>,
    ) {
        if let Ok(mut lock) = self.registered_called.lock() {
            *lock = true;
        }
    }

    fn sign(&self, _credential_id: i64, data: Vec<u8>) -> Result<Vec<u8>, BetoCoreErrorFfi> {
        if let Ok(mut lock) = self.sign_called.lock() {
            *lock = true;
        }
        Ok(data)
    }

    fn update_local_discovery_credentials(
        &self,
        _local_discovery_credentials: Vec<LocalDiscoveryCredentialSetFfi>,
        handle: std::sync::Arc<IdentityUpdateHandleFfi>,
    ) {
        if let Ok(mut lock) = self.update_creds_called.lock() {
            *lock = true;
        }
        handle.on_complete();
    }
}

#[tokio::test]
async fn test_adapter_registration() {
    let mock = MockIdentityProviderFfi::new();
    let registered_flag = mock.registered_called.clone();
    let mut adapter = RustIdentityProviderAdapter::new(Box::new(mock));

    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    adapter.on_provider_registered(tx).await;

    assert!(registered_flag.lock().is_ok_and(|g| *g));
}

#[tokio::test]
async fn test_adapter_sign() {
    let mock = MockIdentityProviderFfi::new();
    let sign_flag = mock.sign_called.clone();
    let adapter = RustIdentityProviderAdapter::new(Box::new(mock));

    let data = vec![1, 2, 3];
    let result = adapter.sign(123, &data);

    assert!(sign_flag.lock().is_ok_and(|g| *g));
    assert!(result.is_ok_and(|r| r == data));
}

#[tokio::test]
async fn test_adapter_update_creds() {
    let mock = MockIdentityProviderFfi::new();
    let update_flag = mock.update_creds_called.clone();
    let adapter = RustIdentityProviderAdapter::new(Box::new(mock));

    let result = adapter.update_local_discovery_credentials(std::collections::HashMap::new()).await;

    assert!(update_flag.lock().is_ok_and(|g| *g));
    assert!(result.is_ok());
}
