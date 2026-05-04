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
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
//

use crate::api::{
    MdnsApi, MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsLibError,
    MdnsRegistrationError, MdnsRegistrationHandle,
};
use async_trait::async_trait;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

/// A dummy implementation of `MdnsApi` for JNI.
pub struct JniMdns;

#[async_trait]
impl MdnsApi for JniMdns {
    fn get() -> Result<Self, MdnsLibError> {
        Ok(Self)
    }

    async fn start_discovery(
        &self,
        _request: crate::api::MdnsDiscoveryRequest,
    ) -> Result<Box<dyn MdnsDiscoveryHandle>, MdnsDiscoveryError> {
        Ok(Box::new(DummyMdnsDiscoveryHandle))
    }

    async fn start_registration(
        &self,
        _request: crate::api::MdnsRegistrationRequest,
    ) -> Result<Box<dyn MdnsRegistrationHandle>, MdnsRegistrationError> {
        Ok(Box::new(DummyMdnsRegistrationHandle))
    }
}

/// A dummy implementation of `MdnsDiscoveryHandle` for JNI.
struct DummyMdnsDiscoveryHandle;
#[async_trait]
impl MdnsDiscoveryHandle for DummyMdnsDiscoveryHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        let (_, rx) = unbounded_channel();
        Ok(rx)
    }
    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        Ok(())
    }
}

/// A dummy implementation of `MdnsRegistrationHandle` for JNI.
struct DummyMdnsRegistrationHandle;
#[async_trait]
impl MdnsRegistrationHandle for DummyMdnsRegistrationHandle {
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        Ok(())
    }
}
