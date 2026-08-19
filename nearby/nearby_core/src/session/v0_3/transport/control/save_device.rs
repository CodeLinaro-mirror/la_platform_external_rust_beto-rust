// Copyright 2026 Google LLC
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

use super::{SaveDeviceRequestPayload, SaveDeviceResponsePayload};
use crate::session::v0_3::transport::TransportError;
use async_trait::async_trait;

#[async_trait]
pub trait SaveDeviceInitiator: Send + Sync {
    async fn request_save_device(
        &self,
        request: SaveDeviceRequestPayload,
    ) -> Result<SaveDeviceResponsePayload, TransportError>;
}

#[async_trait]
pub trait SaveDeviceResponder: Send + Sync {
    async fn next_save_device_request(&self) -> Option<SaveDeviceRequestPayload>;
    async fn respond_to_save_device_request(
        &self,
        response: SaveDeviceResponsePayload,
    ) -> Result<(), TransportError>;
}
