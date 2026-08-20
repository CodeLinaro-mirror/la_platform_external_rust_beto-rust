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

//! This module defines the traits and types for managing V3 device sessions.
//!
//! A device session represents a secure communication channel between two physical devices.
//! It manages underlying connections (e.g. QUIC paths over different mediums), handles session
//! establishment, cancellation, medium migration, and provides secure message transmission.

#![allow(dead_code, unused)]

mod client_session;
mod device_session_impl;

use crate::discovery::{DeviceUniqueId, IdentityHandle};
use crate::medium::{ConnectionInfo, ConnectionMedium, MediumManager};
use crate::session::v0_3::data_link::DataLinkFactory;
use crate::session::v0_3::transport::TransportFactory;
use crate::session::v0_3::transport::{
    AuthContext, ComposedQuicConnection, IncomingQuicConnection,
};
use crate::session::SessionError;
use crate::{
    AuthenticationResult, ClientSession, ClientSessionId, DeviceInfo, DeviceToDeviceError,
    HttpRequest, HttpResponse, OptimizationProfile, ServerAuthenticationResult, SessionConfig,
    WebTransportSession,
};
use async_trait::async_trait;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use unified_protocol_common::ServiceId;

/// Trait definition for instantiating new physical device sessions.
#[cfg_attr(test, mockall::automock)]
pub(super) trait DeviceSessionFactory: Send + Sync {
    /// Constructs a new [`DeviceSession`] for a remote device.
    fn create_device_session(
        &self,
        device_id: &DeviceUniqueId,
        medium_manager: Arc<dyn MediumManager>,
        data_link_factory: Arc<dyn DataLinkFactory>,
        transport_factory: Arc<dyn TransportFactory>,
        connection_info_listener: watch::Receiver<Vec<ConnectionInfo>>,
    ) -> Arc<dyn DeviceSession>;
}

/// Represents a secure session context established with a specific remote device.
///
/// Implementations of this trait manage the multiplexed client and server sessions running over
/// the same secure device connection, handling lifecycle events like creation, cancellation,
/// accept, and rejection.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
pub(super) trait DeviceSession: Send + Sync {
    /// Initiates a new logical client session over this device session.
    ///
    /// # Arguments
    /// * `service_id` - The Service ID for the new session.
    /// * `identity_handle` - Optional handle to the device's local identity.
    /// * `optimization_profile` - Defines target performance/radio tradeoffs.
    /// * `session_config` - Configuration settings for the session.
    /// * `cancellation_token` - Token used to abort the creation process.
    async fn create_session(
        self: Arc<Self>,
        service_id: ServiceId,
        identity_handle: Option<IdentityHandle>,
        optimization_profile: OptimizationProfile,
        session_config: SessionConfig,
        cancellation_token: CancellationToken,
    ) -> Result<AuthenticationResult<Box<dyn ClientSession>>, SessionError>;

    /// Removes a client session (canceling if pending, rejecting if in PIN compare, or closing if authenticated).
    ///
    /// # Arguments
    /// * `session_id` - The identifier of the client session to remove.
    /// * `is_cancel` - Whether this removal stems from a cancellation request.
    async fn remove_session(&self, session_id: u64, is_cancel: bool);

    /// Accepts an incoming client session request.
    ///
    /// # Arguments
    /// * `session_id` - The identifier of the client session to accept.
    async fn accept_session(self: Arc<Self>, session_id: u64) -> Result<(), SessionError>;

    /// Sends an HTTP request over a specific client session.
    ///
    /// # Arguments
    /// * `session_id` - The client session ID.
    /// * `request` - The HTTP request structure to transmit.
    async fn send_http_request(
        &self,
        session_id: u64,
        request: HttpRequest,
    ) -> Result<HttpResponse, DeviceToDeviceError>;

    /// Creates a WebTransport session on top of this device session.
    async fn create_web_transport_session(
        &self,
    ) -> Result<Box<dyn WebTransportSession>, DeviceToDeviceError>;

    /// Injects a new connection path (e.g. from an incoming connection or medium migration)
    ///
    /// # Arguments
    /// * `medium` - The physical medium of the injected connection.
    /// * `quic_connection` - The QUIC connection wrapper.
    async fn inject_incoming_quic_connection(
        &self,
        medium: ConnectionMedium,
        quic_connection: Box<dyn IncomingQuicConnection>,
    );

    fn take_incoming_client_session_receiver(
        &self,
    ) -> Option<mpsc::Receiver<Option<(ServiceId, ServerAuthenticationResult)>>>;

    /// Returns a watch receiver of the active/inactive state of this device session.
    fn active_state(&self) -> watch::Receiver<bool>;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
