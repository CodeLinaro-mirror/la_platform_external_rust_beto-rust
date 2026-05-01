// Copyright 2025 Google LLC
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
// limitations under the License.
//
//

//! This crate provides a C-compatible FFI layer for the `nearby_core` library,
//! allowing it to be used from other languages. It uses `uniffi` to generate
//! the language bindings.

use crate::types::{
    BetoCoreErrorFfi, BroadcastRequestFfi, ConnectionConstraintsFfi, ConnectionEventFfi,
    ConnectionRequestFfi, DiscoveryEventFfi, DiscoveryRequestFfi, LocalDeviceInfoFfi,
    NearbyActiveDiscoveryFfi, NearbyDeviceFfi, PayloadFfi,
};
use log::{info, warn};
use nearby_core::{
    BetoCoreClient as BetoCoreClientTrait, DiscoveryEvent, NearbyActiveDiscovery, PayloadId,
};
use std::sync::{Arc, OnceLock};
use tokio::runtime::Runtime;
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::{mpsc, watch};

pub use crate::v2::*;

uniffi::setup_scaffolding!();

#[cfg(target_os = "android")]
pub mod android;
/// Identity adapter module.
pub mod identity_adapter;
#[cfg(test)]
mod identity_tests;
pub mod identity_types;
#[cfg(target_vendor = "apple")]
mod ios;
pub mod types;
pub mod v2;

/// The global tokio runtime for the FFI layer.
static RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// The entry point to the Beto Core API.
#[derive(uniffi::Object)]
pub struct BetoCoreClient {
    client: Arc<dyn BetoCoreClientTrait>,
}

impl Default for BetoCoreClient {
    fn default() -> Self {
        Self::new()
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl BetoCoreClient {
    /// Creates a new `BetoCoreClient`.
    #[uniffi::constructor]
    pub fn new() -> Self {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let runtime = RUNTIME.get().unwrap();
        runtime.block_on(async {
            let client = nearby_core::new_client();
            info!("BetoCoreClient instance created");
            Self { client }
        })
    }

    /// Starts broadcasting the presence of the local device to nearby devices.
    pub async fn start_broadcast(
        &self,
        request: BroadcastRequestFfi,
    ) -> Result<Arc<BroadcastHandle>, BetoCoreErrorFfi> {
        info!("FFI: start_broadcast called with request: {request:?}");
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let result = async {
            let mut handle = self.client.start_broadcast(request.try_into()?).await?;
            let active_discovery = AsyncMutex::new(handle.nearby_active_discovery());
            #[allow(clippy::expect_used)]
            let incoming_connections =
                handle.incoming_connections().expect("First subscription, never fails.");
            Ok(Arc::new(BroadcastHandle {
                handle: AsyncMutex::new(Some(handle)),
                active_discovery,
                incoming_connections: AsyncMutex::new(incoming_connections),
            }))
        }
        .await;
        match &result {
            Ok(_) => info!("FFI: start_broadcast finished successfully"),
            Err(e) => info!("FFI: start_broadcast finished with error: {e:?}"),
        }
        result
    }

    /// Starts the discovery process to find nearby devices.
    pub async fn start_discovery(
        &self,
        request: DiscoveryRequestFfi,
    ) -> Result<Arc<DiscoveryHandle>, BetoCoreErrorFfi> {
        info!("FFI: start_discovery called with request: {request:?}");
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let result = async {
            let mut handle = self.client.start_discovery(request.try_into()?).await?;
            #[allow(clippy::expect_used)]
            let event_receiver = handle.events().expect("First subscription, never fails.");
            Ok(Arc::new(DiscoveryHandle {
                handle: AsyncMutex::new(Some(handle)),
                event_receiver: AsyncMutex::new(event_receiver),
            }))
        }
        .await;

        match &result {
            Ok(_) => info!("FFI: start_discovery finished successfully"),
            Err(e) => info!("FFI: start_discovery finished with error: {e:?}"),
        }
        result
    }

    /// Connects to a specific nearby device.
    pub async fn connect(
        &self,
        device: NearbyDeviceFfi,
        connection_request: ConnectionRequestFfi,
    ) -> Result<Arc<ConnectionHandle>, BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let handle = self.client.connect(&device.try_into()?, connection_request.into()).await?;
        Ok(Arc::new(ConnectionHandle { handle }))
    }

    /// Retrieves the current broadcast session ID.
    pub fn current_broadcast_session_id(&self) -> Option<Vec<u8>> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        self.client.broadcast_session_id().borrow().clone()
    }
    /// Updates the local device information.
    pub async fn update_device_info(
        &self,
        device_info: LocalDeviceInfoFfi,
    ) -> Result<(), BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        Ok(nearby_core::update_device_info(device_info.into()).await?)
    }

    /// Register an identity provider with an identity provider configuration.
    /// The identity provider will be automatically unregistered when the underlying implementation
    /// drops the IdentityProviderEvent sender channel received on registration.
    pub fn register_identity_provider(
        &self,
        provider: Box<dyn crate::identity_types::IdentityProviderFfi>,
        config: crate::identity_types::IdentityProviderConfigFfi,
    ) {
        #[cfg(feature = "encrypted_identity")]
        {
            // SAFETY: It's a fatal error if the runtime is not initialized.
            #[allow(clippy::unwrap_used)]
            let _ = RUNTIME.get().unwrap().enter();
            let adapter = crate::identity_adapter::RustIdentityProviderAdapter::new(provider);
            let config = identity_manager::types::IdentityProviderConfig {
                provider_name: unified_protocol_common::ProviderName(config.provider_name),
                visibility_scopes: config.visibility_scopes.into_iter().map(|l| l.into()).collect(),
            };
            nearby_core::register_identity_provider(Box::new(adapter), config);
        }
        #[cfg(not(feature = "encrypted_identity"))]
        {
            warn!("register_identity_provider called but encrypted_identity feature is disabled");
            let _ = provider;
            let _ = config;
        }
    }
}

/// A handle for managing an ongoing broadcast process.
#[derive(uniffi::Object)]
pub struct BroadcastHandle {
    handle: AsyncMutex<Option<Box<dyn nearby_core::BroadcastHandle>>>,
    active_discovery: AsyncMutex<watch::Receiver<NearbyActiveDiscovery>>,
    incoming_connections: AsyncMutex<mpsc::Receiver<Box<dyn nearby_core::ConnectionHandle>>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl BroadcastHandle {
    /// Retrieves the next incoming connection from a peer device.
    pub async fn incoming_connection(&self) -> Option<Arc<ConnectionHandle>> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let mut incoming_connections = self.incoming_connections.lock().await;
        let handle = incoming_connections.recv().await?;
        Some(Arc::new(ConnectionHandle { handle }))
    }

    /// Waits for and returns the next update on the presence and proximity of active nearby
    /// devices performing discovery.
    ///
    /// Returns `None` if the broadcast handle is closed.
    pub async fn nearby_active_discovery(&self) -> Option<NearbyActiveDiscoveryFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let mut active_discovery = self.active_discovery.lock().await;
        if active_discovery.changed().await.is_err() {
            return None;
        }
        let active_discovery = active_discovery.borrow_and_update().clone().into();
        Some(active_discovery)
    }

    /// Stops the broadcast operation.
    pub async fn stop(&self) {
        let handle = self.handle.lock().await.take();
        if let Some(handle) = handle {
            handle.close().await;
        } else {
            warn!("Handle closed multiple times");
        }
    }
}

/// A handle for managing a discovery process.
#[derive(uniffi::Object)]
pub struct DiscoveryHandle {
    handle: AsyncMutex<Option<Box<dyn nearby_core::DiscoveryHandle>>>,
    event_receiver: AsyncMutex<mpsc::Receiver<DiscoveryEvent>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DiscoveryHandle {
    /// Retrieves the next discovery event from the stream.
    pub async fn event(&self) -> Option<DiscoveryEventFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let mut event_receiver = self.event_receiver.lock().await;
        let event = event_receiver.recv().await;
        event.map(Into::into)
    }

    /// Updates the parameters of an ongoing discovery operation.
    pub async fn update(&self, request: DiscoveryRequestFfi) -> Result<(), BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let handle = self.handle.lock().await;
        if let Some(handle) = handle.as_ref() {
            Ok(handle.update(request.try_into()?).await?)
        } else {
            Err(BetoCoreErrorFfi::InvalidHandle)
        }
    }

    /// Stops the discovery operation.
    pub async fn stop(&self) {
        info!("FFI: DiscoveryHandle::stop called");
        let handle = self.handle.lock().await.take();
        if let Some(handle) = handle {
            info!("FFI: >>> Calling handle.close()");
            handle.close().await;
            info!("FFI: <<< handle.close() returned");
        } else {
            warn!("FFI: DiscoveryHandle::stop: Handle closed multiple times");
        }
        info!("FFI: DiscoveryHandle::stop finished");
    }
}

/// A handle for managing a connection with a peer device.
#[derive(uniffi::Object)]
pub struct ConnectionHandle {
    handle: Box<dyn nearby_core::ConnectionHandle>,
}

#[uniffi::export(async_runtime = "tokio")]
impl ConnectionHandle {
    /// Retrieves the next connection event from the stream.
    pub async fn event(&self) -> Result<Option<ConnectionEventFfi>, BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let handle = self.handle.clone();
        let event = handle.event().await;
        match event {
            Some(e) => Ok(Some(e.try_into()?)),
            None => Ok(None),
        }
    }

    /// Explicitly disconnects the connection.
    /// Closes the connection with an optional reason.
    pub async fn disconnect(&self, reason: Option<Vec<u8>>) -> Result<(), BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        let handle = self.handle.clone();
        handle.close(reason).await;
        Ok(())
    }

    /// Updates the bandwidth requirement for the active connection.
    pub async fn update_connection_constraints(
        &self,
        connection_constraints: ConnectionConstraintsFfi,
    ) -> Result<(), BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let _ = RUNTIME.get().unwrap().enter();
        Ok(self.handle.update_connection_constraints(connection_constraints.into()).await?)
    }

    /// Sends a payload to the connected device.
    pub fn send(&self, payload: PayloadFfi) -> Result<(), BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let runtime = RUNTIME.get().unwrap();
        runtime.block_on(async { Ok(self.handle.send(payload.into())?) })
    }

    /// Cancels the transfer of given payload.
    pub fn cancel(&self, payload_id: u64) -> Result<(), BetoCoreErrorFfi> {
        // SAFETY: It's a fatal error if the runtime is not initialized.
        #[allow(clippy::unwrap_used)]
        let runtime = RUNTIME.get().unwrap();
        runtime.block_on(async { Ok(self.handle.cancel(PayloadId(payload_id))?) })
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests;
