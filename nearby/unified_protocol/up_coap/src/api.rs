// Copyright 2026 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use async_trait::async_trait;
pub use unified_protocol_common::AuthMode;

/// Errors returned by the public APIs of the `up_coap` crate.
#[derive(Debug, thiserror::Error)]
pub enum UpCoapError {
    /// The transport or operation is not supported.
    #[error("Not supported: {0}")]
    NotSupported(String),

    /// Authentication (TLS handshake) failed.
    #[error("Authentication failed: {0}")]
    AuthenticationFailed(String),

    /// An underlying I/O error occurred.
    #[error("I/O error: {0}")]
    IoError(#[from] std::io::Error),

    /// A TLS-related error occurred after authentication.
    #[error("TLS error: {0}")]
    TlsError(String),

    /// A transport adapter encryption or decryption error occurred.
    #[error("Transport adapter error: {0}")]
    TransportAdapterError(String),

    /// A CoAP packet serialization or deserialization error occurred.
    #[error("Message format error: {0}")]
    MessageError(String),

    /// The operation timed out.
    #[error("Timeout")]
    Timeout,

    /// An internal error occurred.
    #[error("Internal error: {0}")]
    Internal(String),
}

impl From<crate::rfc8323::MessageError> for UpCoapError {
    fn from(e: crate::rfc8323::MessageError) -> Self {
        UpCoapError::MessageError(e.to_string())
    }
}

impl From<crate::transport_adapter::TransportAdapterError> for UpCoapError {
    fn from(e: crate::transport_adapter::TransportAdapterError) -> Self {
        UpCoapError::TransportAdapterError(format!("{e:?}"))
    }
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
    /// The FETCH method (Code 0.05).
    Fetch = 5,
    /// The PATCH method (Code 0.06).
    Patch = 6,
    /// The iPATCH method (Code 0.07).
    IPatch = 7,
}

/// Represents a CoAP response code.
///
/// These codes indicate the result of a CoAP request, similar to HTTP status codes
/// but optimized for constrained environments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoapResponseCode {
    /// 2.01 Created
    Created = 65,
    /// 2.02 Deleted
    Deleted = 66,
    /// 2.03 Valid
    Valid = 67,
    /// 2.04 Changed
    Changed = 68,
    /// 2.05 Content: The request was successful and the response contains a representation.
    Success = 69,
    /// 2.31 Continue: The server has received the request and is waiting for more blocks.
    Continue = 95,
    /// 4.00 Bad Request: The request could not be understood by the server.
    BadRequest = 128,
    /// 4.01 Unauthorized
    Unauthorized = 129,
    /// 4.03 Forbidden
    Forbidden = 131,
    /// 4.04 Not Found: The server has not found anything matching the request path.
    NotFound = 132,
    /// 4.05 Method Not Allowed
    MethodNotAllowed = 133,
    /// 5.00 Internal Server Error
    InternalServerError = 160,
    /// 5.01 Not Implemented
    NotImplemented = 161,
    /// 5.03 Service Unavailable
    ServiceUnavailable = 163,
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
    async fn send_request(&self, request: CoapRequest) -> Result<CoapResponse, UpCoapError>;
    /// Sends a control message to the peer.
    async fn send_control_message(&self, message: &[u8]) -> Result<(), UpCoapError>;
    /// Returns the CoAP client event, this is mainly for the control message on the client side.
    async fn next_event(&self) -> Option<CoapClientEvent>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError>;
    /// Sends a Ping signal and waits for a Pong. Only supported for reliable transports.
    async fn ping(&self) -> Result<(), UpCoapError> {
        Err(UpCoapError::NotSupported("Ping not supported by this transport".to_string()))
    }
    /// Sends an Abort signal to terminate the connection. Only supported for reliable transports.
    async fn abort(&self, _reason: &str) -> Result<(), UpCoapError> {
        Err(UpCoapError::NotSupported("Abort not supported by this transport".to_string()))
    }
    /// Sends a Release signal to gracefully terminate the connection. Only supported for reliable transports.
    async fn release(&self) -> Result<(), UpCoapError> {
        Err(UpCoapError::NotSupported("Release not supported by this transport".to_string()))
    }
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
    async fn respond(&self, response: CoapResponse) -> Result<(), UpCoapError>;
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
    async fn send_control_message(&self, message: &[u8]) -> Result<(), UpCoapError>;
    /// Exports TLS keying material.
    async fn export_tls_keying_material(
        &self,
        out_len: usize,
        label: &str,
    ) -> Result<Vec<u8>, UpCoapError>;
}

/// A CoAP server
#[async_trait]
pub trait CoapServer: Send + Sync {
    /// Returns the next server event.
    async fn next_event(&self) -> Option<CoapServerEvent>;
}
