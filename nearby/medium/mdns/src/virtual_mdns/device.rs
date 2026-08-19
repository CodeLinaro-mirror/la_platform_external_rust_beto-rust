// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
// http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// limitations under the License.

use crate::api::{
    MdnsApi, MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsDiscoveryRequest,
    MdnsLibError, MdnsRegistrationError, MdnsRegistrationHandle, MdnsRegistrationRequest,
    MdnsServiceInfoKey,
};
use async_trait::async_trait;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};

use super::{DiscoveryState, RegistrationState, VirtualMdnsDevice};

struct ApiSharedState {
    registrations: HashMap<MdnsServiceInfoKey, (u16, HashMap<String, String>)>,
    discoveries: HashMap<String, mpsc::UnboundedSender<MdnsDiscoveryEvent>>,
    registration_state_tx: watch::Sender<RegistrationState>,
    discovery_state_tx: watch::Sender<DiscoveryState>,
}

/// Virtual implementation of `MdnsApi` that interacts with an `MdnsEnvironment`.
#[derive(Clone)]
pub struct VirtualMdnsApi {
    local_ip: Arc<Mutex<Option<IpAddr>>>,
    shared_state: Arc<Mutex<ApiSharedState>>,
    registration_state_rx: watch::Receiver<RegistrationState>,
    discovery_state_rx: watch::Receiver<DiscoveryState>,
}

impl Default for VirtualMdnsApi {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualMdnsApi {
    /// Creates a new `VirtualMdnsApi` instance.
    pub fn new() -> Self {
        let (reg_tx, reg_rx) = watch::channel(RegistrationState::default());
        let (disc_tx, disc_rx) = watch::channel(DiscoveryState::default());

        Self {
            local_ip: Arc::new(Mutex::new(None)),
            shared_state: Arc::new(Mutex::new(ApiSharedState {
                registrations: HashMap::new(),
                discoveries: HashMap::new(),
                registration_state_tx: reg_tx,
                discovery_state_tx: disc_tx,
            })),
            registration_state_rx: reg_rx,
            discovery_state_rx: disc_rx,
        }
    }
}

impl VirtualMdnsDevice for VirtualMdnsApi {
    fn ip(&self) -> Option<IpAddr> {
        *self.local_ip.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_ip(&self, ip: IpAddr) {
        *self.local_ip.lock().unwrap_or_else(|e| e.into_inner()) = Some(ip);
    }

    fn registration_state_rx(&self) -> watch::Receiver<RegistrationState> {
        self.registration_state_rx.clone()
    }

    fn discovery_state_rx(&self) -> watch::Receiver<DiscoveryState> {
        self.discovery_state_rx.clone()
    }
}

#[async_trait]
impl MdnsApi for VirtualMdnsApi {
    fn get() -> Result<Self, MdnsLibError> {
        Err(MdnsLibError::InternalError)
    }

    async fn start_discovery(
        &self,
        request: MdnsDiscoveryRequest,
    ) -> Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let service_type = request.service_type.clone();

        {
            let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
            let _ = shared.discoveries.insert(service_type.clone(), tx);
            let _ = shared
                .discovery_state_tx
                .send(DiscoveryState { discoveries: shared.discoveries.clone() });
        }

        let handle: Box<dyn MdnsDiscoveryHandle> = Box::new(VirtualMdnsDiscoveryHandle {
            service_type,
            receiver: Some(rx),
            shared_state: self.shared_state.clone(),
        });
        Ok(handle)
    }

    async fn start_registration(
        &self,
        request: MdnsRegistrationRequest,
    ) -> Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError> {
        let key = MdnsServiceInfoKey {
            service_name: request.service_name.clone(),
            service_type: request.service_type.clone(),
        };

        {
            let mut shared = self.shared_state.lock().unwrap_or_else(|e| e.into_inner());
            let _ = shared.registrations.insert(key.clone(), (request.port, request.attributes));
            let _ = shared
                .registration_state_tx
                .send(RegistrationState { services: shared.registrations.clone() });
        }

        let handle: Box<dyn MdnsRegistrationHandle> = Box::new(VirtualMdnsRegistrationHandle {
            key,
            shared_state: self.shared_state.clone(),
        });
        Ok(handle)
    }
}

// -----------------------------------------------------------------------------
// Virtual Handles
// -----------------------------------------------------------------------------

/// Virtual discovery handle for mDNS.
pub struct VirtualMdnsDiscoveryHandle {
    service_type: String,
    receiver: Option<mpsc::UnboundedReceiver<MdnsDiscoveryEvent>>,
    shared_state: Arc<Mutex<ApiSharedState>>,
}

impl Drop for VirtualMdnsDiscoveryHandle {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared_state.lock() {
            let _ = shared.discoveries.remove(&self.service_type);
            let _ = shared
                .discovery_state_tx
                .send(DiscoveryState { discoveries: shared.discoveries.clone() });
        }
    }
}

#[async_trait]
impl MdnsDiscoveryHandle for VirtualMdnsDiscoveryHandle {
    fn events(
        &mut self,
    ) -> Result<mpsc::UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        self.receiver.take().ok_or(MdnsDiscoveryError::ShouldBeCalledOnlyOnce)
    }

    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        Ok(())
    }
}

/// Virtual registration handle for mDNS.
pub struct VirtualMdnsRegistrationHandle {
    key: MdnsServiceInfoKey,
    shared_state: Arc<Mutex<ApiSharedState>>,
}

impl Drop for VirtualMdnsRegistrationHandle {
    fn drop(&mut self) {
        if let Ok(mut shared) = self.shared_state.lock() {
            let _ = shared.registrations.remove(&self.key);
            let _ = shared
                .registration_state_tx
                .send(RegistrationState { services: shared.registrations.clone() });
        }
    }
}

#[async_trait]
impl MdnsRegistrationHandle for VirtualMdnsRegistrationHandle {
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        Ok(())
    }
}
