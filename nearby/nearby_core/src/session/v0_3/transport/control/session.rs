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

use super::{ClientSessionRequestPayload, ClientSessionResponsePayload};
use crate::session::v0_3::transport::TransportError;
use async_trait::async_trait;

#[async_trait]
pub trait ClientSessionInitiator: Send + Sync {
    async fn request_client_session(
        &self,
        request: ClientSessionRequestPayload,
    ) -> Result<ClientSessionResponsePayload, TransportError>;
}

#[async_trait]
pub trait ClientSessionResponder: Send + Sync {
    async fn next_client_session_request(&self) -> Option<ClientSessionRequestPayload>;
    async fn respond_to_client_session_request(
        &self,
        response: ClientSessionResponsePayload,
    ) -> Result<(), TransportError>;
}
