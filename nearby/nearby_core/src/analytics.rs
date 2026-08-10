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
pub type VisibilityScope = unified_protocol_common::VisibilityScope;
pub type DeviceType = unified_protocol_common::DeviceType;
pub type DeviceCapability = common::data_elements::DeviceCapability;
pub type ServiceId = common::data_elements::ServiceId;

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum BroadcastProtocol {
    Presence {
        service_id: ServiceId,
        data_elements: std::collections::HashSet<DataElement>,
        visibility_scope: VisibilityScope,
        device_capabilities: Option<std::collections::HashSet<DeviceCapability>>,
    },
}

impl From<&BroadcastProtocol> for DiscoveryProtocol {
    fn from(value: &BroadcastProtocol) -> Self {
        match value {
            BroadcastProtocol::Presence { service_id, .. } => {
                DiscoveryProtocol::Presence { service_id: *service_id }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DataElement {
    TxPower(i8),
    GoogleCastId([u8; 32]),
    ContextSequenceNumber(u8),
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub enum DiscoveryProtocol {
    Presence { service_id: ServiceId },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DeviceInfo {
    Presence {
        name: String,
        is_name_truncated: bool,
        image_url: Option<String>,
        device_type: DeviceType,
        data_elements: std::collections::HashSet<DataElement>,
        visibility_scope: VisibilityScope,
    },
    Legacy {
        endpoint_info: Vec<u8>,
    },
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
#[allow(clippy::enum_variant_names)]
pub enum ConnectionFailureCause {
    MediumFailure,
    BandWidthUpgradeFailure,
    ProtocolFailure,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IncomingPayloadType {
    Bytes { total_bytes: usize },
    Streaming,
    File { offset: usize, file_name: String, parent_folder: Option<String>, size: usize },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct PayloadId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PayloadContent {
    Bytes(Vec<u8>),
    Streaming(Vec<u8>),
    File(FilePayload),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FilePayload {
    FromFd { fd: i32, size: usize, file_name: String, parent_folder: Option<String> },
    FromPath { file_name: String, parent_folder: Option<String>, size: usize, offset: usize },
}

pub trait PinCodeValidator: Send + Sync + std::fmt::Debug {
    fn pin_code(&self) -> &str;
    fn accept(self: Box<Self>);
    fn reject(self: Box<Self>, reason: Option<Vec<u8>>);
}

#[derive(Debug)]
pub enum AuthenticationResult {
    Private,
    MutualAcquaintances,
    Acquaintances { pin_code_validator: Box<dyn PinCodeValidator> },
    Public { pin_code_validator: Box<dyn PinCodeValidator> },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Payload {
    id: PayloadId,
    content: std::sync::Arc<PayloadContent>,
    is_sensitive: bool,
}

impl Payload {
    pub fn new(id: PayloadId, content: PayloadContent, is_sensitive: bool) -> Self {
        Self { id, content: std::sync::Arc::new(content), is_sensitive }
    }
    pub fn id(&self) -> PayloadId {
        self.id
    }
    pub fn content(&self) -> &PayloadContent {
        &self.content
    }
    pub fn is_sensitive(&self) -> bool {
        self.is_sensitive
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum OutgoingTransferState {
    Queued,
    Transferring { bytes_sent: usize },
    TransferFailed,
    TransferComplete,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum IncomingTransferState {
    Transferring { bytes_received: usize },
    TransferFailed,
    PayloadReceived { payload: Payload },
}

#[derive(Debug)]
pub enum ConnectionEvent {
    Queued,
    ConnectionFailed {
        cause: ConnectionFailureCause,
    },
    ConnectionInit {
        device_info: Option<DeviceInfo>,
        auth_result: AuthenticationResult,
        provider: Option<String>,
        handshake_data: Option<Vec<u8>>,
    },
    Connected,
    Rejected,
    BandwidthUpgradeFailed,
    BandwidthUpgraded {
        peer_ip_address: Option<std::net::IpAddr>,
    },
    OutgoingTransfer {
        payload_id: PayloadId,
        state: OutgoingTransferState,
    },
    IncomingTransfer {
        payload_id: PayloadId,
        incoming_payload_type: IncomingPayloadType,
        state: IncomingTransferState,
    },
    Disconnected {
        reason: Option<Vec<u8>>,
    },
}
use anyhow::Error;
use log::{info, warn};
use std::io;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Duration;
use tempfile::TempDir;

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

// TODO: determine what's the key for connection because we support multiple sessions now.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct ConnectionKey {
    pub(crate) service_id: ServiceId,
    pub(crate) direction: ConnectionDirection,
    pub(crate) device_unique_id: DeviceUniqueId,
}

// Define all possible events.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(crate) enum DiscoveryErrorCode {
    ExistingServiceId,
    MediumError,
    CodecError,
    Unknown,
}

impl From<&crate::discovery::DiscoveryError> for DiscoveryErrorCode {
    fn from(error: &crate::discovery::DiscoveryError) -> Self {
        match error {
            crate::discovery::DiscoveryError::ExistingServiceId { .. } => {
                DiscoveryErrorCode::ExistingServiceId
            }
            crate::discovery::DiscoveryError::MediumRequestFailure(_) => {
                DiscoveryErrorCode::MediumError
            }
            crate::discovery::DiscoveryError::IdentityCodec(_)
            | crate::discovery::DiscoveryError::DecodingIdentityCodec(_) => {
                DiscoveryErrorCode::CodecError
            }
            _ => DiscoveryErrorCode::Unknown,
        }
    }
}

// TODO: define event struct / enum after getting more into business logging logic. Current enum is just a placeholder.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug)]
pub(crate) enum AnalyticsEvent {
    // Session events
    DiscoveryStarted {
        service_id: ServiceId,
        visibility_scope: VisibilityScope,
    },
    OnDeviceDiscovered {
        service_id: ServiceId,
        device_id: u64,
        medium: crate::medium::ScanMedium,
    },
    DiscoveryStopped {
        service_id: ServiceId,
        error: Option<DiscoveryErrorCode>,
    },
    BroadcastStarted {
        service_id: ServiceId,
    },
    BroadcastStopped {
        service_id: ServiceId,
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
        identify_type: VisibilityScope,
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
