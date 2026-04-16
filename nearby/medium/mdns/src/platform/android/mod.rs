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
//
// limitations under the License.
//
//

/// FFI for the Android mDNS implementation.
pub mod ffi;
mod utils;

use crate::api::{
    MdnsApi, MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsDiscoveryRequest,
    MdnsLibError, MdnsRegistrationError, MdnsRegistrationHandle, MdnsRegistrationRequest,
    MdnsResult, MdnsServiceInfoKey,
};
use crate::platform::android::ffi::{
    MdnsDiscoveryEventFfi, MdnsDiscoveryHandleFfi, MdnsRegistrationHandleFfi,
};
use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use log::{info, warn};
use std::sync::{Arc, OnceLock};
use tokio::sync::mpsc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

static MDNS: OnceLock<Arc<dyn ffi::MdnsFfi>> = OnceLock::new();

/// A UniFFI object representing the Android mDNS manager.
/// Its methods are implemented in Kotlin by the `MdnsManager` class.
pub fn setup_mdns(mdns: Arc<dyn ffi::MdnsFfi>) {
    info!("Initializing mDNS Android dependencies");
    _ = MDNS.set(mdns);
}

/// The Android implementation of the `MdnsApi` trait.
pub(crate) struct AndroidMdns {}

#[async_trait]
impl MdnsApi for AndroidMdns {
    fn get() -> Result<Self, MdnsLibError>
    where
        Self: Sized,
    {
        if MDNS.get().is_none() {
            return Err(MdnsLibError::NotInitialized);
        }
        Ok(Self {})
    }

    /// Starts mDNS service discovery on the Android platform.
    async fn start_discovery(
        &self,
        request: MdnsDiscoveryRequest,
    ) -> Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError> {
        #[allow(clippy::expect_used)]
        let mdns = MDNS.get().expect("Android mDNS not initialized");
        let ffi_request = ffi::MdnsDiscoveryRequestFfi { service_type: request.service_type };
        let event_receiver = mdns.start_discovery(ffi_request).map_err(|e| match e {
            ffi::MdnsDiscoveryErrorFfi::StartDiscoveryFailed => {
                MdnsDiscoveryError::StartDiscoveryFailed
            }
            ffi::MdnsDiscoveryErrorFfi::StopDiscoveryFailed => {
                MdnsDiscoveryError::StopDiscoveryFailed
            }
        })?;
        Ok(Box::new(MdnsDiscoveryHandleImpl::new(event_receiver)))
    }

    /// Registers an mDNS service on the Android platform.
    async fn start_registration(
        &self,
        request: MdnsRegistrationRequest,
    ) -> Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError> {
        #[allow(clippy::expect_used)]
        let mdns = MDNS.get().expect("Android mDNS not initialized");
        let ffi_request = ffi::MdnsRegistrationRequestFfi::from(request);
        let handle = mdns.start_registration(ffi_request)?;
        Ok(Box::new(MdnsRegisterHandleImpl { handle }))
    }
}

/// Implementation of the `MdnsDiscoveryHandle` trait for the Android platform.
/// It wraps the FFI handle provided by the Kotlin side and adapts the event stream.
struct MdnsDiscoveryHandleImpl {
    discovery_handle: Arc<dyn MdnsDiscoveryHandleFfi>,
    result_listening_task: JoinHandle<()>,
    discovery_result_receiver: Option<UnboundedReceiver<MdnsDiscoveryEvent>>,
}

#[async_trait]
impl MdnsDiscoveryHandle for MdnsDiscoveryHandleImpl {
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        self.discovery_result_receiver.take().ok_or(MdnsDiscoveryError::ShouldBeCalledOnlyOnce)
    }

    /// Stops mDNS service discovery on the Android platform.
    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        self.discovery_handle.stop_discovery().await.map_err(|e| match e {
            ffi::MdnsDiscoveryErrorFfi::StartDiscoveryFailed => {
                MdnsDiscoveryError::StartDiscoveryFailed
            }
            ffi::MdnsDiscoveryErrorFfi::StopDiscoveryFailed => {
                MdnsDiscoveryError::StopDiscoveryFailed
            }
        })?;
        Ok(())
    }
}

impl Drop for MdnsDiscoveryHandleImpl {
    fn drop(&mut self) {
        self.result_listening_task.abort();
    }
}

impl MdnsDiscoveryHandleImpl {
    /// Creates a new `MdnsDiscoveryHandleImpl`, spawning a task to bridge
    /// events from the FFI handle to a Rust channel.
    fn new(discovery_handle: Arc<dyn MdnsDiscoveryHandleFfi>) -> Self {
        let (discovery_result_sender, discovery_result_receiver) = mpsc::unbounded_channel();
        let result_listening_task =
            Self::listen_to_discovery_events(discovery_handle.clone(), discovery_result_sender);
        Self {
            discovery_handle,
            result_listening_task,
            discovery_result_receiver: Some(discovery_result_receiver),
        }
    }

    /// A background task to listen for events from the FFI discovery handle.
    /// It converts `MdnsDiscoveryEventFfi` events to `MdnsDiscoveryEvent` events,
    /// and uses a map to track known services to send `Discovered` events only
    /// for new services or services with updated information.
    fn listen_to_discovery_events(
        discovery_handle: Arc<dyn MdnsDiscoveryHandleFfi>,
        discovery_result_sender: UnboundedSender<MdnsDiscoveryEvent>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut pending_resolution = HashSet::<MdnsServiceInfoKey>::new();
            let mut known_services = HashMap::<MdnsServiceInfoKey, MdnsResult>::new();

            while let Some(event) = discovery_handle.event().await {
                match event {
                    MdnsDiscoveryEventFfi::ServiceFound { key } => {
                        info!(
                            "mDNS Service Found {key:?}, pending resolution: {pending_resolution:?}"
                        );
                        let api_key: MdnsServiceInfoKey = key.clone().into();
                        if !pending_resolution.contains(&api_key)
                            && !known_services.contains_key(&api_key)
                        {
                            let _ = pending_resolution.insert(api_key.clone());
                            let handle = discovery_handle.clone();
                            std::mem::drop(tokio::spawn(async move {
                                if let Err(e) = handle.resolve(key).await {
                                    warn!("Failed to initiate resolve for {api_key:?}: {e:?}");
                                }
                            }));
                        }
                    }
                    MdnsDiscoveryEventFfi::ServiceResolved { key, result } => {
                        let api_key: MdnsServiceInfoKey = key.into();
                        let _ = pending_resolution.remove(&api_key);
                        let api_result: MdnsResult = result.into();
                        if known_services.get(&api_key) != Some(&api_result) {
                            info!("mDNS Service resolved {api_key:?} {api_result:?}");
                            let _ = known_services.insert(api_key.clone(), api_result.clone());
                            if let Err(err) =
                                discovery_result_sender.send(MdnsDiscoveryEvent::Discovered {
                                    key: api_key,
                                    result: api_result,
                                })
                            {
                                warn!("Failed to send mdns Discovered event: {err}");
                                break;
                            }
                        }
                    }
                    MdnsDiscoveryEventFfi::ServiceLost { key } => {
                        let api_key: MdnsServiceInfoKey = key.into();
                        let _ = pending_resolution.remove(&api_key);
                        if known_services.remove(&api_key).is_some() {
                            if let Err(err) = discovery_result_sender
                                .send(MdnsDiscoveryEvent::Lost { key: api_key })
                            {
                                warn!("Failed to send mdns Lost event: {err}");
                                break;
                            }
                        }
                    }
                    MdnsDiscoveryEventFfi::ResolutionFailed { key, error } => {
                        let api_key: MdnsServiceInfoKey = key.into();
                        let _ = pending_resolution.remove(&api_key);
                        warn!("Failed to resolve {api_key:?}: {error:?}");
                    }
                };
            }
        })
    }
}

/// Implementation of the `MdnsRegistrationHandle` trait for the Android platform.
/// It simply wraps the FFI registration handle.
struct MdnsRegisterHandleImpl {
    handle: Arc<dyn MdnsRegistrationHandleFfi>,
}

#[async_trait]
impl MdnsRegistrationHandle for MdnsRegisterHandleImpl {
    /// Unregisters an mDNS service on the Android platform.
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        self.handle.stop_registration().await?;
        Ok(())
    }
}

impl From<ffi::MdnsRegistrationErrorFfi> for MdnsRegistrationError {
    fn from(error: ffi::MdnsRegistrationErrorFfi) -> Self {
        match error {
            ffi::MdnsRegistrationErrorFfi::RegistrationFailed => {
                MdnsRegistrationError::RegistrationFailed
            }
            ffi::MdnsRegistrationErrorFfi::UnregistrationFailed => {
                MdnsRegistrationError::UnregistrationFailed
            }
        }
    }
}
