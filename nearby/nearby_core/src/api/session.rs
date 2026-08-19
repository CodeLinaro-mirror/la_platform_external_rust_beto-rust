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

use crate::api::{
    DeviceInfo, DeviceToDeviceError, HttpRequest, HttpResponse, OptimizationProfile,
    VisibilityScope, WebTransportSession,
};
use async_trait::async_trait;
use std::fmt::Debug;
use tokio::sync::oneshot;
use tokio::sync::oneshot::Receiver;
use tokio_util::sync::CancellationToken;

/// Base trait for all types of sessions.
#[async_trait]
pub trait Session: Send + Sync {
    /// Returns the unique identifier for this client session.
    fn client_session_id(&self) -> &ClientSessionId;

    /// Closes the session and releases resources.
    async fn close(&self);

    /// Notifies session close event.
    fn on_closed(&self) -> Option<oneshot::Receiver<()>>;
}

#[async_trait]
impl<T: Session + ?Sized> Session for Box<T> {
    fn client_session_id(&self) -> &ClientSessionId {
        self.as_ref().client_session_id()
    }

    async fn close(&self) {
        self.as_ref().close().await;
    }

    fn on_closed(&self) -> Option<Receiver<()>> {
        (**self).on_closed()
    }
}

/// A client-side session with a nearby device.
///
/// Provides methods for sending HTTP requests, creating WebTransport sessions,
/// and splitting off new sessions with different optimization profiles.
#[async_trait]
pub trait ClientSession: Session {
    /// Sends an HTTP request and returns the response.
    async fn send_request(&self, request: HttpRequest)
        -> Result<HttpResponse, DeviceToDeviceError>;

    /// Creates a WebTransport session for this session.
    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError>;

    /// Creates a new client session from this session with the specified optimization profile.
    ///
    /// Negotiating a new session is a heavyweight operation and will trigger radio medium
    /// upgrades or downgrades.
    ///
    /// The call will block until the new session is available.
    ///
    /// # Arguments
    /// * `optimization_profile` - The optimization profile for the new session.
    ///
    /// # Returns
    /// A [Result] containing the new [ClientSession] on success.
    async fn split_session(
        &self,
        optimization_profile: OptimizationProfile,
        cancellation_token: CancellationToken,
    ) -> Result<Box<dyn ClientSession>, DeviceToDeviceError>;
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
#[async_trait]
pub trait PinCompareHandler<S: Session>: Send + Sync + Debug {
    /// Returns the client session ID.
    fn client_session_id(&self) -> &ClientSessionId;

    /// Returns the device info.
    fn device_info(&self) -> &DeviceInfo;

    /// Returns the PIN code to be displayed to the user.
    fn pin_code(&self) -> &str;
    /// Retrieves the unsecured metadata provided by the peer, if any.
    fn unsecured_metadata(&self) -> Option<&[u8]>;
    /// Accepts the PIN code and returns the established session.
    async fn accept(self: Box<Self>) -> Result<S, DeviceToDeviceError>;
    /// Rejects the PIN code and terminates the connection attempt.
    async fn reject(self: Box<Self>);
}

/// Error indicating a failure to parse a `ClientSessionId` into a `u64`.
#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum ClientSessionIdError {
    /// The string is not a valid hex string.
    #[error("invalid hex: {0}")]
    InvalidHex(String),
    /// The decoded byte length is invalid (must be exactly 8 bytes for u64).
    #[error("invalid length: expected 8 bytes, got {0}")]
    InvalidLength(usize),
}

/// Identifier for an individual client session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ClientSessionId(pub String);

impl From<u64> for ClientSessionId {
    fn from(id: u64) -> Self {
        ClientSessionId(hex::encode(id.to_le_bytes()))
    }
}

impl TryFrom<ClientSessionId> for u64 {
    type Error = ClientSessionIdError;

    fn try_from(id: ClientSessionId) -> Result<Self, Self::Error> {
        let bytes =
            hex::decode(&id.0).map_err(|e| ClientSessionIdError::InvalidHex(e.to_string()))?;
        let array: [u8; 8] =
            bytes.try_into().map_err(|v: Vec<u8>| ClientSessionIdError::InvalidLength(v.len()))?;
        Ok(u64::from_le_bytes(array))
    }
}

impl TryFrom<&ClientSessionId> for u64 {
    type Error = ClientSessionIdError;

    fn try_from(id: &ClientSessionId) -> Result<Self, Self::Error> {
        let bytes =
            hex::decode(&id.0).map_err(|e| ClientSessionIdError::InvalidHex(e.to_string()))?;
        let array: [u8; 8] =
            bytes.try_into().map_err(|v: Vec<u8>| ClientSessionIdError::InvalidLength(v.len()))?;
        Ok(u64::from_le_bytes(array))
    }
}

/// Represents a server-side session, established when a client connects to a registered
/// service.
///
/// This session represents an ongoing interaction with a single connected client.
/// It provides a stream of [`ServerSideClientSessionEvent`]s to handle incoming requests.
#[async_trait]
pub trait ServerSideClientSession: Session {
    /// Clones the session into a new box.
    fn box_clone(&self) -> Box<dyn ServerSideClientSession>;

    /// Returns the device information associated with the remote client.
    fn device(&self) -> &DeviceInfo;

    /// Returns the visibility scope under which the remote device was authenticated.
    fn visibility_scope(&self) -> VisibilityScope;

    /// Returns the next event for this server session.
    ///
    /// This method waits for incoming requests (HTTP, CoAP, etc.) or state changes.
    /// Returns `None` if the session has ended or been closed.
    async fn client_session_event(&self) -> Option<ServerSideClientSessionEvent>;
}

/// Events that can occur on a [`ServerSideClientSession`].
///
/// These events represent incoming requests from a connected client.
pub enum ServerSideClientSessionEvent {
    /// An incoming HTTP request.
    Http(Box<dyn HttpRequestHandler>),
    /// An incoming WebTransport session request.
    WebTransport(Box<dyn WebTransportSession>),
}

/// Trait for handling incoming HTTP requests on the server side.
#[async_trait]
pub trait HttpRequestHandler: Send + Sync {
    /// Takes ownership of the received HTTP request, if available.
    fn take_request(&self) -> Option<HttpRequest>;
    /// Sends an HTTP response back to the client.
    async fn respond(&self, response: HttpResponse) -> Result<(), DeviceToDeviceError>;
}

impl Clone for Box<dyn ServerSideClientSession> {
    fn clone(&self) -> Box<dyn ServerSideClientSession> {
        self.box_clone()
    }
}

/// Represents the result of an authentication attempt from the server side.
pub type ServerAuthenticationResult = AuthenticationResult<Box<dyn ServerSideClientSession>>;

/// A handler for managing the PIN code comparison process on the server side.
pub type ServerPinCompareHandler = dyn PinCompareHandler<Box<dyn ServerSideClientSession>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::DeviceInfo;

    #[test]
    fn test_client_session_id_default() {
        let session_id = ClientSessionId::default();
        assert_eq!(session_id.0, "");
    }

    #[test]
    fn test_client_session_id_conversions() {
        let original: u64 = 0x1234567890abcdef;
        let session_id = ClientSessionId::from(original);

        let parsed_owned = u64::try_from(session_id.clone());
        assert_eq!(parsed_owned, Ok(original));

        let parsed_ref = u64::try_from(&session_id);
        assert_eq!(parsed_ref, Ok(original));

        // Test non-hex characters returns InvalidHex error
        let invalid_hex = ClientSessionId("not-hex-chars-12".to_string());
        assert!(matches!(u64::try_from(invalid_hex), Err(ClientSessionIdError::InvalidHex(_))));

        // Test odd length returns InvalidHex error
        let odd_len = ClientSessionId("1".to_string());
        assert!(matches!(u64::try_from(odd_len), Err(ClientSessionIdError::InvalidHex(_))));

        // Test valid hex but invalid byte length (must be 8 bytes / 16 chars)
        let short_len = ClientSessionId("12".to_string());
        assert_eq!(u64::try_from(short_len), Err(ClientSessionIdError::InvalidLength(1)));
    }

    #[test]
    fn test_device_info_default() {
        let device_info = DeviceInfo::default();
        assert_eq!(device_info.id(), 0);
        assert_eq!(device_info.name().raw_device_name(), "");
        assert_eq!(device_info.profile_image_url(), None);
    }
}
