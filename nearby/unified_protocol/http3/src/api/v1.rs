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
// See the License for the specific language governing permissions and
// limitations under the License.
//

use crate::{Http3ConnectionEvent, Http3Error, HttpRequest, HttpResponse, PeerInfo};
use async_trait::async_trait;

/// A trait for an HTTP/3 client.
#[async_trait]
pub trait Http3Client: Send + Sync {
    /// Retrieves the next connection event from the stream.
    async fn event(&self) -> Option<Http3ConnectionEvent>;
    /// Sends an HTTP request.
    ///
    /// This method returns immediately after the request headers are sent. If the request
    /// contains a body, the body is streamed in the background.
    ///
    /// # Arguments
    ///
    /// * `request` - The HTTP request to send.
    ///
    /// # Returns
    ///
    /// * `Result<u64, Http3Error>` - The stream ID used for the request on success, or an error.
    async fn request(&self, request: HttpRequest) -> Result<u64, Http3Error>;
    /// Sends a control message to the peer.
    async fn send_control_message(&self, message: &[u8]) -> Result<(), Http3Error>;
    /// Closes the connection.
    ///
    /// # Arguments
    ///
    /// * `reason` - An optional human-readable reason for the closure.
    async fn close(&self, reason: Option<&[u8]>) -> Result<(), Http3Error>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error>;
}

/// A trait for an HTTP/3 server.
#[async_trait]
pub trait Http3Server: Send + Sync {
    /// Retrieves the next connection event from the stream.
    async fn event(&self) -> Option<Http3ConnectionEvent>;
    /// Sends an HTTP response.
    ///
    /// This method returns immediately after the response headers are sent. If the response
    /// contains a body, the body is streamed in the background.
    ///
    /// # Arguments
    ///
    /// * `peer_info` - Information about the peer to send the response to.
    /// * `stream_id` - The ID of the stream to send the response on.
    /// * `response` - The HTTP response to send.
    ///
    /// # Returns
    ///
    /// * `Result<(), Http3Error>` - Ok on success, or an error.
    async fn send_response(
        &self,
        peer_info: PeerInfo,
        stream_id: u64,
        response: HttpResponse,
    ) -> Result<(), Http3Error>;
    /// Sends a control message to the peer.
    async fn send_control_message(
        &self,
        peer_info: PeerInfo,
        message: &[u8],
    ) -> Result<(), Http3Error>;
    /// Closes all active connections.
    ///
    /// # Arguments
    ///
    /// * `reason` - An optional human-readable reason for the closure.
    async fn close(&self, reason: Option<&[u8]>) -> Result<(), Http3Error>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        peer_info: PeerInfo,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, Http3Error>;
}
