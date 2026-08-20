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

use async_trait::async_trait;
use mdns::api::{
    MdnsDiscoveryError, MdnsDiscoveryEvent, MdnsDiscoveryHandle, MdnsRegistrationError,
    MdnsRegistrationHandle,
};
use tokio::sync::mpsc::UnboundedReceiver;

pub struct FakeMdnsDiscoveryHandle;
#[async_trait]
impl MdnsDiscoveryHandle for FakeMdnsDiscoveryHandle {
    fn events(&mut self) -> Result<UnboundedReceiver<MdnsDiscoveryEvent>, MdnsDiscoveryError> {
        todo!()
    }
    async fn stop_discovery(self: Box<Self>) -> Result<(), MdnsDiscoveryError> {
        todo!()
    }
}
pub struct FakeMdnsRegistrationHandle;
#[async_trait]
impl MdnsRegistrationHandle for FakeMdnsRegistrationHandle {
    async fn stop_registration(self: Box<Self>) -> Result<(), MdnsRegistrationError> {
        todo!()
    }
}
