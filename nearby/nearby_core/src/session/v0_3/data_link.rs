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

//! This module defines the traits and data structures for managing data links between devices,
//! roughly corresponding to OSI Layer 2.

#![allow(dead_code, unused)]

use crate::medium::{ConnectionInfo, ConnectionMedium};
use crate::{OptimizationProfile, ServerAuthenticationResult};
use async_trait::async_trait;

pub mod control;
pub use control::*;

pub(crate) mod connection_constraints;
pub(crate) use connection_constraints::*;

use crate::discovery::DiscoveryEngine;
use crate::service_registration::BroadcastEngine;
use crate::session::v0_3::transport::{
    ComposedQuicConnection, IncomingQuicConnection, OutgoingQuicConnection,
};
use crate::session::SessionError;
use identity_manager::types::IdentityHandle;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use unified_protocol_common::ServiceId;

/// Unique identifier for physical connection paths.
pub(super) type ConnectionId = u64;

/// Factory pattern for creating physical data link management wrappers.
#[async_trait]
#[cfg_attr(test, mockall::automock)]
#[allow(dead_code)]
pub(crate) trait DataLinkFactory: Send + Sync {
    /// Instantiates a new DeviceDataLink layer.
    ///
    /// # Arguments
    /// * `connection_info_list_observer` - Watch receiver containing updated peer connection info.
    fn create(
        &self,
        connection_info_list_observer: watch::Receiver<Vec<ConnectionInfo>>,
        broadcast_engine: Arc<dyn BroadcastEngine>,
        discovery_engine: Arc<dyn DiscoveryEngine>,
    ) -> Box<dyn DeviceDataLink>;
}

/// Constraint update is cancellable and sequential, use an ID so that the provided socket can be matched to the constraint-update request.
///
/// The number keeps increasing when update_connection_constraints is called.
pub(super) type RequestId = u64;

/// Output wrapper containing the status of a connection path upgrade/migration.
#[allow(dead_code)]
#[derive(Clone, Default)]
pub(super) struct QuicConnectionUpdateResult {
    /// Request sequence ID tracking the upgrade action.
    pub(super) request_id: RequestId,
    /// The upgraded QUIC connection context, if successful.
    pub(super) quic_connection: Option<Arc<dyn ComposedQuicConnection>>,
    /// Any error encountered during migration.
    pub(super) error: Option<DataLinkError>,
}

/// Interface for updating and managing physical/medium layer transport properties.
#[async_trait]
#[allow(dead_code)]
#[cfg_attr(test, mockall::automock)]
pub(super) trait DeviceDataLink: Send + Sync + 'static {
    /// Notifies the link layer of changes in required constraints or active connections.
    async fn update_connection_constraints(
        &self,
        request_id: RequestId,
        identity_handle: Option<IdentityHandle>,
        connection_constraints: Option<ConnectionConstraints>,
    );

    /// Updates the active QUIC connection path currently bound to this link.
    async fn update_incoming_quic_connection(
        &self,
        request_id: RequestId,
        quic_connection: Box<dyn IncomingQuicConnection>,
    );

    fn take_incoming_client_session_receiver(
        &self,
    ) -> Option<mpsc::Receiver<Option<(ServiceId, ServerAuthenticationResult)>>>;

    /// Captures the receiver for tracking link migration/upgrade results.
    fn quic_connection_update_state(&self) -> watch::Receiver<QuicConnectionUpdateResult>;

    fn active_state(&self) -> watch::Receiver<bool>;

    /// Disconnects the link layer, shutting down radio paths.
    async fn disconnect(self: Box<Self>);
}

/// Error returned by data-link operations.
#[derive(thiserror::Error, Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum DataLinkError {
    /// Failed to establish or update the physical link.
    #[error("connection failure: {0}")]
    ConnectionFailure(String),
    /// No available connection info could be chosen.
    #[error("not connectable")]
    NotConnectable,
    /// The requested medium or network resource is currently busy.
    #[error("resource busy")]
    ResourceBusy,
    /// The connection attempt was aborted or cancelled.
    #[error("connection aborted")]
    ConnectionAborted,
    /// Internal error
    #[error("Internal error (usually it means Oxide bug {0})")]
    InternalError(String),
}

#[cfg(test)]
mod tests;
