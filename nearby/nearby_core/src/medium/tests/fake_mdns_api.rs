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

use async_trait::async_trait;
use mdns::api::{
    MdnsApi, MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsDiscoveryRequest,
    MdnsLibError, MdnsRegistrationError, MdnsRegistrationHandle, MdnsRegistrationRequest,
};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

static MDNS_API: LazyLock<FakeMdnsApi> = LazyLock::new(FakeMdnsApi::new);

#[derive(Clone)]
pub(crate) struct FakeMdnsApi {
    inner: Arc<Mutex<FakeMdnsApiInner>>,
}

struct FakeMdnsApiInner {
    last_func_calls: Vec<FuncCall>,
    start_discovery_results: Vec<Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError>>,
    start_registration_results: Vec<Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError>>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum FuncCall {
    StartDiscovery { request: MdnsDiscoveryRequest },
    StartRegistration { request: MdnsRegistrationRequest },
}

#[async_trait]
impl MdnsApi for FakeMdnsApi {
    fn get() -> Result<Self, MdnsLibError>
    where
        Self: Sized,
    {
        Ok(MDNS_API.clone())
    }

    async fn start_discovery(
        &self,
        request: MdnsDiscoveryRequest,
    ) -> Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(FuncCall::StartDiscovery { request });
        inner.start_discovery_results.pop().unwrap()
    }

    async fn start_registration(
        &self,
        request: MdnsRegistrationRequest,
    ) -> Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError> {
        let mut inner = self.inner.lock().unwrap();
        inner.last_func_calls.push(FuncCall::StartRegistration { request });
        inner.start_registration_results.pop().unwrap()
    }
}

impl FakeMdnsApi {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeMdnsApiInner {
                last_func_calls: vec![],
                start_discovery_results: vec![],
                start_registration_results: vec![],
            })),
        }
    }

    pub(crate) fn reset(&self) {
        *self.inner.lock().unwrap() = FakeMdnsApiInner {
            last_func_calls: vec![],
            start_discovery_results: vec![],
            start_registration_results: vec![],
        };
    }

    pub(crate) fn last_func_call(&self) -> Option<FuncCall> {
        self.inner.lock().unwrap().last_func_calls.pop()
    }

    pub(crate) fn set_start_discovery_result(
        &self,
        result: Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError>,
    ) {
        self.inner.lock().unwrap().start_discovery_results.push(result);
    }

    pub(crate) fn set_start_registration_result(
        &self,
        result: Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError>,
    ) {
        self.inner.lock().unwrap().start_registration_results.push(result);
    }
}

pub(crate) struct FakeMdnsDiscoveryHandle {
    event_receiver: Option<UnboundedReceiver<MdnsDiscoveryEvent>>,
}

#[async_trait]
impl MdnsDiscoveryHandle for FakeMdnsDiscoveryHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        self.event_receiver.take().ok_or(MdnsDiscoveryError::ShouldBeCalledOnlyOnce)
    }

    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        Ok(())
    }
}

impl FakeMdnsDiscoveryHandle {
    pub(crate) fn new() -> (Self, UnboundedSender<MdnsDiscoveryEvent>) {
        let (event_sender, event_receiver) = unbounded_channel();
        (Self { event_receiver: Some(event_receiver) }, event_sender)
    }
}

pub(crate) struct FakeMdnsRegistrationHandle {}

#[async_trait]
impl MdnsRegistrationHandle for FakeMdnsRegistrationHandle {
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        Ok(())
    }
}
