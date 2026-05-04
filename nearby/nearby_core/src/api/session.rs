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

#[cfg(not(any(feature = "blaze", feature = "soong")))]
use crate::api::{CoapRequest, CoapResponse};
use crate::api::{
    DeviceInfo, DeviceToDeviceError, HttpRequest, HttpResponse, OptimizationProfile,
    VisibilityScope, WebTransportSession,
};
use async_trait::async_trait;
use std::fmt::Debug;

/// Base trait for all types of sessions.
pub trait Session: Send + Sync {}

impl<T: Session + ?Sized> Session for Box<T> {}

/// A client session that uses the Constrained Application Protocol (CoAP) for communication.
///
/// CoAP is a specialized web transfer protocol for use with constrained nodes and
/// constrained networks (e.g., low-power, lossy). It provides a request/response
/// interaction model between application endpoints and includes key concepts of the Web
/// such as URIs and Internet media types.
#[async_trait]
pub trait SmallMessageClientSession: Session {
    /// Sends a CoAP request and returns the response.
    ///
    /// This is an asynchronous operation that waits for the peer to acknowledge
    /// and respond to the request.
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn send_request(&self, request: CoapRequest)
        -> Result<CoapResponse, DeviceToDeviceError>;

    /// Creates a new high-bandwidth session (HTTP/3) from this session.
    ///
    /// Negotiating a high-bandwidth medium is a heavyweight operation and will trigger radio medium
    /// and bandwidth upgrades. This can add setup time if a high-bandwidth medium is not already
    /// available.
    ///
    /// The call will block until the high bandwidth session is available.
    ///
    /// High-bandwidth sessions can be expensive in terms of power and should only be held when high
    /// throughput is needed.
    ///
    /// These sessions are not hierarchical, meaning the client is responsible for tracking and closing
    /// them independently.
    ///
    /// # Arguments
    /// * `optimization_profile` - The optimization profile for the new session.
    ///
    /// # Returns
    /// A [Result] containing the [HighBandwidthClientSession] on success.
    async fn split_high_bandwidth_session(
        &self,
        optimization_profile: OptimizationProfile,
    ) -> Result<Box<dyn HighBandwidthClientSession>, DeviceToDeviceError>;

    /// Closes the session and releases resources.
    async fn close(self: Box<Self>);
}

/// Represents a high-bandwidth client-side session with a nearby device.
///
/// A high-bandwidth session provides additional methods for creating HTTP and
/// WebTransport clients.
#[async_trait]
pub trait HighBandwidthClientSession: SmallMessageClientSession {
    /// Sends an HTTP request and returns the response.
    async fn send_request(&self, request: HttpRequest)
        -> Result<HttpResponse, DeviceToDeviceError>;

    /// Creates a WebTransport session for this session.
    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError>;

    /// Creates a new client session optimized for fast small messages (CoAP) from this session.
    ///
    /// These sessions are not hierarchical, meaning the client is responsible for tracking and closing
    /// them independently.
    ///
    /// # Returns
    /// A [Result] containing the [SmallMessageClientSession] on success.
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    async fn split_small_message_session(
        &self,
    ) -> Result<Box<dyn SmallMessageClientSession>, DeviceToDeviceError>;
}

/// Represents the result of an authentication attempt.
pub enum AuthenticationResult<S: Session> {
    /// The device has been successfully authenticated and a session is ready.
    Authenticated {
        /// The established session.
        session: S,
        /// The PIN code to be displayed to the user if the peer needs to verify it.
        ///
        /// This is used when the local device has authenticated the peer, but the peer
        /// still needs to authenticate the local device by having the user compare PINs.
        pin_code: Option<String>,
        /// The unsecured metadata provided by the peer, if any.
        unsecured_metadata: Option<Vec<u8>>,
    },
    /// PIN code comparison is required to establish trust.
    PinCodeCompareRequired {
        /// A handler for managing the PIN comparison process.
        pin_compare_handler: Box<dyn PinCompareHandler<S>>,
    },
}

/// A handler for managing the PIN code comparison process.
pub trait PinCompareHandler<S: Session>: Send + Sync + Debug {
    /// Returns the PIN code to be displayed to the user.
    fn pin_code(&self) -> &str;
    /// Retrieves the unsecured metadata provided by the peer, if any.
    fn unsecured_metadata(&self) -> Option<&[u8]>;
    /// Returns true if a single-button confirmation (without typing a PIN) is allowed.
    fn pin_compare_single_confirm_allowed(&self) -> bool;
    /// Accepts the PIN code and returns the established session.
    fn accept(self: Box<Self>) -> Result<S, DeviceToDeviceError>;
    /// Rejects the PIN code and terminates the connection attempt.
    fn reject(self: Box<Self>);
}

/// Identifier for an individual client session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClientSessionId(pub String);

/// Represents a server-side session, established when a client connects to a registered
/// service.
///
/// This session represents an ongoing interaction with a single connected client.
/// It provides a stream of [`ServerSessionEvent`]s to handle incoming requests.
#[async_trait]
pub trait ServerSession: Session {
    /// Clones the session into a new box.
    fn box_clone(&self) -> Box<dyn ServerSession>;

    /// Returns the unique identifier for this client session.
    fn client_session_id(&self) -> &ClientSessionId;

    /// Returns the device information associated with the remote client.
    fn device(&self) -> &DeviceInfo;

    /// Returns the visibility scope under which the remote device was authenticated.
    fn visibility_scope(&self) -> VisibilityScope;

    /// Returns the next event for this server session.
    ///
    /// This method waits for incoming requests (HTTP, CoAP, etc.) or state changes.
    /// Returns `None` if the session has ended or been closed.
    async fn server_session_event(&self) -> Option<ServerSessionEvent>;
}

/// Events that can occur on a [`ServerSession`].
///
/// These events represent incoming requests from a connected client.
pub enum ServerSessionEvent {
    /// An incoming HTTP request.
    Http(Box<dyn HttpRequestHandler>),
    /// An incoming CoAP request.
    #[cfg(not(any(feature = "blaze", feature = "soong")))]
    Coap(Box<dyn CoapRequestHandler>),
    /// An incoming WebTransport session request.
    WebTransport(Box<dyn WebTransportSession>),
}

/// Trait for handling incoming HTTP requests on the server side.
#[async_trait]
pub trait HttpRequestHandler: Send + Sync {
    /// Returns the received HTTP request.
    fn request(&self) -> &HttpRequest;
    /// Sends an HTTP response back to the client.
    async fn respond(&self, response: HttpResponse) -> Result<(), DeviceToDeviceError>;
}

/// Trait for handling incoming CoAP requests on the server side.
#[cfg(not(any(feature = "blaze", feature = "soong")))]
#[async_trait]
pub trait CoapRequestHandler: Send + Sync {
    /// Returns the received CoAP request.
    fn request(&self) -> &CoapRequest;
    /// Sends a CoAP response back to the client.
    async fn respond(&self, response: CoapResponse) -> Result<(), DeviceToDeviceError>;
}

impl Clone for Box<dyn ServerSession> {
    fn clone(&self) -> Box<dyn ServerSession> {
        self.box_clone()
    }
}

/// Represents the result of an authentication attempt from the server side.
pub type ServerAuthenticationResult = AuthenticationResult<Box<dyn ServerSession>>;

/// A handler for managing the PIN code comparison process on the server side.
pub type ServerPinCompareHandler = dyn PinCompareHandler<Box<dyn ServerSession>>;
