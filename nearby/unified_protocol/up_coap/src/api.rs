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
//

use async_trait::async_trait;
pub use unified_protocol_common::AuthMode;

/// Represents a method specified in a CoAP request.
///
/// These correspond to the standard RESTful methods adapted for the Constrained
/// Application Protocol (CoAP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapMethod {
    /// The GET method requests a representation of the specified resource.
    Get,
    /// The POST method submits an entity to the specified resource, often causing
    /// a change in state or side effects on the server.
    Post,
    /// The PUT method replaces all current representations of the target resource
    /// with the request payload.
    Put,
    /// The DELETE method deletes the specified resource.
    Delete,
}

/// Represents a CoAP method code.
///
/// These are the numeric values used in the CoAP message header to specify the request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapCode {
    /// The GET method (Code 0.01).
    Get = 1,
    /// The POST method (Code 0.02).
    Post = 2,
    /// The PUT method (Code 0.03).
    Put = 3,
    /// The DELETE method (Code 0.04).
    Delete = 4,
}

/// Represents a CoAP response code.
///
/// These codes indicate the result of a CoAP request, similar to HTTP status codes
/// but optimized for constrained environments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapResponseCode {
    /// 2.05 Content: The request was successful and the response contains a representation.
    Success = 69,
    /// 4.00 Bad Request: The request could not be understood by the server.
    BadRequest = 128,
    /// 4.04 Not Found: The server has not found anything matching the request path.
    NotFound = 132,
}

/// Represents a CoAP request.
///
/// A CoAP request consists of a method code, a path identifying the resource,
/// and an optional payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoapRequest {
    /// Coap Code
    pub code: CoapCode,
    /// URI path
    pub path: String,
    /// payload
    pub payload: Option<Vec<u8>>,
}

impl CoapRequest {
    /// Creates a new `CoapRequest`.
    pub fn new(code: CoapCode, path: impl Into<String>, payload: Option<Vec<u8>>) -> Self {
        Self { code, path: path.into(), payload }
    }

    /// Returns the CoAP method code.
    pub fn code(&self) -> CoapCode {
        self.code
    }

    /// Returns the request path.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the request payload, if any.
    pub fn payload(&self) -> Option<&[u8]> {
        self.payload.as_deref()
    }
}

/// Represents a CoAP response.
///
/// A CoAP response includes a response code indicating the outcome and an
/// optional payload containing the requested data or error details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoapResponse {
    /// The CoAP response code
    pub code: CoapResponseCode,
    /// The CoAP payload
    pub payload: Option<Vec<u8>>,
}

impl CoapResponse {
    /// Creates a new `CoapResponse`.
    pub fn new(code: CoapResponseCode, payload: Option<Vec<u8>>) -> Self {
        Self { code, payload }
    }

    /// Returns the CoAP response code.
    pub fn code(&self) -> CoapResponseCode {
        self.code
    }

    /// Returns the response payload, if any.
    pub fn payload(&self) -> Option<&[u8]> {
        self.payload.as_deref()
    }
}

impl Default for CoapResponse {
    fn default() -> Self {
        Self { code: CoapResponseCode::Success, payload: None }
    }
}

/// A client that uses the Constrained Application Protocol (CoAP) for communication.
#[async_trait]
pub trait CoapClient: Send + Sync {
    /// Sends a CoAP request and returns the response.
    ///
    /// This is an asynchronous operation that waits for the peer to acknowledge
    /// and respond to the request.
    async fn send_request(&self, request: CoapRequest) -> Result<CoapResponse, String>;
    /// Sends a control message to the peer.
    async fn send_control_message(&self, message: &[u8]) -> Result<(), String>;
    /// Returns the CoAP client event, this is mainly for the control message on the client side.
    async fn next_event(&self) -> Option<CoapClientEvent>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, String>;
}

/// The CoAP request handler
///
/// The handler is included in the PeerConnectionEvent::OnCoapRequest, the upper layer app uses this
/// handler to process the request and respond through the respond() function.
#[async_trait]
pub trait CoapRequestHandler: Send + Sync + std::fmt::Debug {
    /// Returns the CoAP request
    fn request(&self) -> &CoapRequest;
    /// Responds with the CoAP response
    async fn respond(&self, response: CoapResponse) -> Result<(), String>;
}

/// Events reported from Coap client.
#[derive(Debug)]
pub enum CoapClientEvent {
    /// A control message is received.
    OnControlMessage(Vec<u8>),
}

/// An event for the CoAP peer connection.
#[derive(Debug)]
pub enum PeerConnectionEvent {
    /// A CoAP request is received.
    OnCoapRequest(Box<dyn CoapRequestHandler>),
    /// A control message is received.
    OnControlMessage(Vec<u8>),
}

/// Events reported from Coap server.
pub enum CoapServerEvent {
    /// A new CoAP connection is established.
    OnPeerConnected {
        /// The peer connection.
        peer_connection: Box<dyn PeerConnection>,
    },
}

impl std::fmt::Debug for CoapServerEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CoapServerEvent::OnPeerConnected { .. } => {
                write!(f, "CoapServerEvent::OnPeerConnected")
            }
        }
    }
}

/// A trait for a CoAP peer connection.
#[async_trait]
pub trait PeerConnection: Send + Sync {
    /// Receives an event from the peer connection.
    async fn next_event(&self) -> Option<PeerConnectionEvent>;
    /// Sends a control message.
    async fn send_control_message(&self, message: &[u8]) -> Result<(), String>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, String>;
}

/// A CoAP server
#[async_trait]
pub trait CoapServer: Send + Sync {
    /// Returns the next server event.
    async fn next_event(&self) -> Option<CoapServerEvent>;
}
