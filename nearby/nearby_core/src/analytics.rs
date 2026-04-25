#![allow(dead_code)]
// Copyright 2025 Google LLC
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

//! The analytics module provides interface for collecting log events and
//! service for processing and uploading the log events, for the purpose of
//! usage and performance analysis.

#[cfg(feature = "clearcut_analytics")]
mod clearcut_telemetry_client;

mod event_builder;
mod flow_manager;
pub(crate) mod logger;
mod phase_builder;
pub(crate) mod service;
pub mod telemetry_client;

#[cfg(feature = "clearcut_analytics")]
use self::clearcut_telemetry_client::ClearcutTelemetryClient;

#[cfg(not(feature = "clearcut_analytics"))]
use anyhow::anyhow;

use self::{logger::AnalyticsLogger, service::AnalyticsService, telemetry_client::TelemetryClient};
use crate::discovery::DeviceUniqueId;
use crate::{
    BroadcastProtocol, ConnectionFailureCause, DeviceInfo, DiscoveryProtocol, IncomingPayloadType,
    PayloadContent, PayloadId,
};
use anyhow::Error;
use log::{info, warn};
use std::io;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Duration;
use tempfile::TempDir;
use unified_protocol_common::VisibilityScope;

use core_analytics_proto::AnalyticsVisibilityScope;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum ConnectionDirection {
    Outgoing,
    Incoming,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum EndpointSide {
    Local,
    Remote,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum PayloadType {
    Bytes,
    Streaming,
    File,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct ConnectionKey {
    pub(crate) protocol: DiscoveryProtocol,
    pub(crate) direction: ConnectionDirection,
    pub(crate) device_unique_id: DeviceUniqueId,
}

// Define all possible events.
// TODO: define event struct / enum after getting more into business logging logic. Current enum is just a placeholder.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug)]
pub(crate) enum AnalyticsEvent {
    // Session events
    DiscoveryStarted {
        protocol: DiscoveryProtocol,
        visibility_scope: VisibilityScope,
    },
    OnDeviceDiscovered {
        protocol: DiscoveryProtocol,
        device_id: u64,
        device_info: DeviceInfo,
    },
    DiscoveryStopped {
        protocol: DiscoveryProtocol,
    },
    BroadcastStarted {
        protocol: BroadcastProtocol,
    },
    BroadcastStopped {
        protocol: BroadcastProtocol,
    },
    ConnectionStarted {
        connection_key: ConnectionKey,
    },
    // TODO: add the medium used for the physical link
    ConnectionInit {
        connection_key: ConnectionKey,
    },
    ConnectionRejected {
        connection_key: ConnectionKey,
        endpoint: EndpointSide,
        reason: Option<Vec<u8>>,
    },
    ConnectionDisconnected {
        connection_key: ConnectionKey,
        endpoint: EndpointSide,
        reason: Option<Vec<u8>>,
    },
    ConnectionFailed {
        connection_key: ConnectionKey,
        cause: ConnectionFailureCause,
    },
    // TODO: add the current medium and the target medium.
    BandwidthUpgradeFailed {
        connection_key: ConnectionKey,
        should_close: bool,
    },
    // TODO: add log for it.
    BandwidthUpgraded {
        connection_key: ConnectionKey,
    },
    IncomingTransferStart {
        connection_key: ConnectionKey,
        payload_id: PayloadId,
        payload_type: PayloadType,
    },
    IncomingTransferComplete {
        payload_id: PayloadId,
        size: usize,
    },
    IncomingTransferFailed {
        payload_id: PayloadId,
    },
    OutgoingTransferInit {
        connection_key: ConnectionKey,
        payload_id: PayloadId,
        size: usize,
        payload_type: PayloadType,
    },
    OutgoingTransferStart {
        payload_id: PayloadId,
    },
    OutgoingTransferComplete {
        payload_id: PayloadId,
    },
    OutgoingTransferFailed {
        payload_id: PayloadId,
    },

    // ... other events to be added.

    // Non-session events
    CredentialUpdateEvent {
        identify_type: AnalyticsVisibilityScope,
    },
    // ... Add more events
}

static ANALYTICS_LOG_DIR: LazyLock<Result<TempDir, io::Error>> = LazyLock::new(tempfile::tempdir);

static TELEMETRY_CLIENT: Mutex<Option<Box<dyn TelemetryClient + Send>>> = Mutex::new(None);

/// The singleton analytics logger, initialized in init_logger().
///
/// The `OnceLock.get_or_init()` ensures that the `AnalyticsLogger` and the `AnalyticsService` are
/// created only once. The `AnalyticsLogger` holds the original `broadcast::Sender`,
/// keeping the channel open for the program's lifetime. Even if all logger clones
/// obtained via `get_logger()` are dropped, the service will continue to run and new
/// loggers can be created later.
static ANALYTICS_LOGGER: OnceLock<AnalyticsLogger> = OnceLock::new();

/// Inits the telemetry client for analytics logger.
/// If it is not initialized, analytics logger will create the default one.
pub fn init_telemetry_client(telemetry_client: Option<Box<dyn TelemetryClient + Send + 'static>>) {
    // SAFETY: A poisoned lock is a panic condition and indicates a bug.
    #[allow(clippy::expect_used)]
    let mut client_guard = TELEMETRY_CLIENT.lock().expect("Poisoned telemetry client lock");
    *client_guard = telemetry_client;
}

/// Inits the singleton analytics logger.
/// The first time this is called, it will initialize the analytics service in the backend.
pub(crate) fn init_logger() {
    info!("Initializing analytics logger");
    let _ = ANALYTICS_LOGGER.get_or_init(|| {
        let logger = AnalyticsLogger::new();
        let provided_client = {
            // SAFETY: A poisoned lock is a panic condition and indicates a bug.
            #[allow(clippy::expect_used)]
            let mut client_guard = TELEMETRY_CLIENT.lock().expect("Poisoned telemetry client lock");
            client_guard.take()
        };
        let client_result = match provided_client {
            Some(client) => Ok(client),
            None => create_default_telemetry_client(),
        };
        match client_result {
            Ok(client) => {
                let _ = AnalyticsService::new(logger.subscribe(), client);
            }
            Err(e) => {
                warn!("Failed because of {e:?}, analytics service will not start.");
            }
        }
        // The logger (containing the sender) is stored in the LazyLock, keeping the channel alive.
        logger
    });
}

/// Returns a reference to the singleton analytics logger.
#[cfg(not(test))]
pub(crate) fn get_logger() -> &'static AnalyticsLogger {
    // SAFETY: It's a fatal error if init is not called before BetoCoreService uses it.
    #[allow(clippy::expect_used)]
    ANALYTICS_LOGGER
        .get()
        .expect("AnalyticsLogger should be initialized before used in BetoCoreService")
}

/// Inits the anayltics logger and returns the reference in test.
#[cfg(test)]
pub(crate) fn get_logger() -> &'static AnalyticsLogger {
    init_logger();
    // SAFETY: Just init before this line.
    #[allow(clippy::expect_used)]
    ANALYTICS_LOGGER
        .get()
        .expect("AnalyticsLogger should be initialized before used in BetoCoreService")
}

#[cfg(any(feature = "blaze", feature = "soong"))]
fn create_default_telemetry_client() -> Result<Box<dyn TelemetryClient + Send + 'static>, Error> {
    Err(anyhow!("GMSCoreLogger not provided in blaze build environment."))
}

// TODO: add other functions for environment in AOSP.
#[cfg(feature = "clearcut_analytics")]
fn create_default_telemetry_client() -> Result<Box<dyn TelemetryClient + Send + 'static>, Error> {
    let client = create_clearcut_telemetry_client()?;
    Ok(Box::new(client))
}

#[cfg(not(any(feature = "blaze", feature = "soong", feature = "clearcut_analytics")))]
fn create_default_telemetry_client() -> Result<Box<dyn TelemetryClient + Send + 'static>, Error> {
    Err(anyhow!("Telemetry client not injected."))
}

#[cfg(feature = "clearcut_analytics")]
fn create_clearcut_telemetry_client() -> Result<ClearcutTelemetryClient, Error> {
    let log_dir = (*ANALYTICS_LOG_DIR).as_ref()?;
    ClearcutTelemetryClient::new(
        get_clearcut_url(),
        get_flush_interval(),
        None,
        log_dir.path().to_path_buf(),
    )
}

#[cfg(test)]
static CLEARCUT_URL: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));
#[cfg(test)]
static FLUSH_INTERVAL: LazyLock<Mutex<Option<Duration>>> = LazyLock::new(|| Mutex::new(None));

#[cfg(test)]
fn get_clearcut_url() -> Option<String> {
    CLEARCUT_URL.lock().ok().and_then(|guard| (*guard).clone())
}

#[cfg(not(test))]
fn get_clearcut_url() -> Option<String> {
    None
}

#[cfg(test)]
pub(crate) fn set_clearcut_url(url: String) {
    if let Ok(mut clearcut_url) = CLEARCUT_URL.lock() {
        *clearcut_url = Some(url);
    }
}

#[cfg(test)]
fn get_flush_interval() -> Option<Duration> {
    FLUSH_INTERVAL.lock().ok().and_then(|guard| *guard)
}

#[cfg(not(test))]
fn get_flush_interval() -> Option<Duration> {
    None
}

#[cfg(test)]
pub(crate) fn set_flush_interval(duration: Duration) {
    if let Ok(mut flush_interval) = FLUSH_INTERVAL.lock() {
        *flush_interval = Some(duration);
    }
}

impl From<bool> for ConnectionDirection {
    fn from(is_incoming_connection: bool) -> Self {
        if is_incoming_connection {
            ConnectionDirection::Incoming
        } else {
            ConnectionDirection::Outgoing
        }
    }
}

impl From<&IncomingPayloadType> for PayloadType {
    fn from(incoming_payload_type: &IncomingPayloadType) -> Self {
        match incoming_payload_type {
            IncomingPayloadType::Bytes { .. } => Self::Bytes,
            IncomingPayloadType::Streaming => Self::Streaming,
            IncomingPayloadType::File { .. } => Self::File,
        }
    }
}

impl From<&PayloadContent> for PayloadType {
    fn from(payload_content: &PayloadContent) -> Self {
        match payload_content {
            PayloadContent::Bytes { .. } => Self::Bytes,
            PayloadContent::Streaming { .. } => Self::Streaming,
            PayloadContent::File { .. } => Self::File,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests;
