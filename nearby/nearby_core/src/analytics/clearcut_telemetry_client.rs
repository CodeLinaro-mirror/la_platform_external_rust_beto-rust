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
//
//

//! This module defines the clearcut telemetry client.

use crate::analytics::telemetry_client::TelemetryClient;
use analytics_logger::{
    AnalyticsLogger as ClearcutAnalyticsLogger, LogBuffer, LogUploader, LoggerError,
};
use anyhow::Error;
use async_trait::async_trait;
use chrono::TimeDelta;
use chrono::Utc;
use clearcut_logger::{
    clearcut_event::ClearcutEvent,
    client_info::ClientType,
    log_buffer::flat_file_buffer::{FlatFileBuffer, FlatFileLogEventWriteBufferError},
    log_uploader::{ClearcutHTTPTransportError, ClearcutUploader, ClearcutUploaderError},
    ClientInfo, LogContext, LogSource,
};
use core_analytics_proto::PresenceClientLog;
use log::{error, info, warn};
use protobuf::Serialize;
use std::path::PathBuf;
use std::result::Result;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio::time;

/// The clearcut telemetry client that writes logs to server via clearcut.
pub struct ClearcutTelemetryClient {
    clearcut_analytics_logger:
        Arc<Mutex<ClearcutAnalyticsLogger<FlatFileBuffer, ClearcutUploader, ClearcutEvent>>>,
    task_handle: JoinHandle<()>,
}

const DEFAULT_CLEARCUT_URL: &str = "https://play.googleapis.com/staging/log/batch";
const DEFAULT_FLUSH_INTERVAL: Duration = Duration::from_secs(1800); // 30 min
const DEFAULT_MAX_BUFFER_SIZE_BYTES: usize = 10000_usize;

impl ClearcutTelemetryClient {
    pub(crate) fn new(
        clearcut_url: Option<String>,
        flush_interval_duration: Option<Duration>,
        max_buffer_size_bytes: Option<usize>,
        log_dir: PathBuf,
    ) -> Result<Self, anyhow::Error> {
        let url = clearcut_url.unwrap_or_else(|| DEFAULT_CLEARCUT_URL.to_string());
        let uploader = ClearcutUploader::new(url.into(), None);
        let buffer_size = max_buffer_size_bytes.unwrap_or(DEFAULT_MAX_BUFFER_SIZE_BYTES);
        let buffer = FlatFileBuffer::new(
            log_dir,
            /* max_file_size_bytes = */ buffer_size / 5,
            /* max_buffer_size_bytes = */ buffer_size,
            /* max_segment_size_bytes = */ buffer_size / 2,
        )?;
        let clearcut_analytics_logger =
            Arc::new(Mutex::new(ClearcutAnalyticsLogger::new(buffer, uploader)));
        let task_handle = start(
            clearcut_analytics_logger.clone(),
            flush_interval_duration.unwrap_or(DEFAULT_FLUSH_INTERVAL),
        );
        Ok(ClearcutTelemetryClient { clearcut_analytics_logger, task_handle })
    }

    async fn log_internal(
        &mut self,
        clearcut_event: ClearcutEvent,
    ) -> Result<(), LoggerError<FlatFileBuffer, ClearcutUploader, ClearcutEvent>> {
        let mut logger_guard = self.clearcut_analytics_logger.lock().await;
        logger_guard.log(clearcut_event)
    }
}

impl Drop for ClearcutTelemetryClient {
    fn drop(&mut self) {
        info!("Aborting flush task for ClearcutTelemetryClient.");
        self.task_handle.abort();
    }
}

#[async_trait]
impl TelemetryClient for ClearcutTelemetryClient {
    async fn log(&mut self, log: PresenceClientLog) -> Result<(), Error> {
        let clearcut_event = ClearcutEvent::new(
            log.serialize().unwrap_or_default(),
            Vec::new(),
            None,
            None,
            None,
            false,
            Vec::new(),
        );
        let log_result = self.log_internal(clearcut_event.clone()).await;

        if let Err(LoggerError::BufferWriteError(
            FlatFileLogEventWriteBufferError::BufferSizeExceeded,
        )) = log_result
        {
            flush_logs(self.clearcut_analytics_logger.clone()).await;
            self.log_internal(clearcut_event).await?;
        }
        Ok(())
    }
}

fn start<B, U>(
    clearcut_analytics_logger: Arc<Mutex<ClearcutAnalyticsLogger<B, U, ClearcutEvent>>>,
    flush_interval_duration: Duration,
) -> JoinHandle<()>
where
    B: LogBuffer<ClearcutEvent> + Send + 'static + std::fmt::Debug,
    B::WriteError: std::fmt::Debug + Send,
    B::ReadError: std::fmt::Debug + Send,
    B::PurgeError: std::fmt::Debug + Send,
    B::LogEventSegment: std::fmt::Debug + Send,
    <B::LogEventSegment as analytics_logger::EventSegment>::EncodeError: std::fmt::Debug + Send,
    U: LogUploader<Metadata = LogContext, UploadError = ClearcutUploaderError>
        + Send
        + 'static
        + std::fmt::Debug,
    U::UploadError: Send,
{
    tokio::spawn(async move {
        loop {
            time::sleep(flush_interval_duration).await;
            flush_logs(clearcut_analytics_logger.clone()).await;
        }
    })
}

async fn flush_logs<B, U>(logger: Arc<Mutex<ClearcutAnalyticsLogger<B, U, ClearcutEvent>>>)
where
    B: LogBuffer<ClearcutEvent> + Send + 'static + std::fmt::Debug,
    B::WriteError: std::fmt::Debug + Send,
    B::ReadError: std::fmt::Debug + Send,
    B::PurgeError: std::fmt::Debug + Send,
    B::LogEventSegment: std::fmt::Debug + Send,
    <B::LogEventSegment as analytics_logger::EventSegment>::EncodeError: std::fmt::Debug + Send,
    U: LogUploader<Metadata = LogContext, UploadError = ClearcutUploaderError>
        + Send
        + 'static
        + std::fmt::Debug,
    U::UploadError: Send,
{
    loop {
        let mut client_info = ClientInfo::new();
        client_info.set_client_type(ClientType::Nearby);
        let mut metadata = LogContext::new();
        metadata.set_client_info(client_info);
        metadata.set_log_source(LogSource::Nearby);

        let mut logger_guard = logger.lock().await;
        let flush_result = logger_guard.flush_logs(metadata).await;
        match flush_result {
            Ok(()) => {
                break;
            }
            Err(LoggerError::UploadError(ClearcutUploaderError::HTTPTransportError(
                ClearcutHTTPTransportError::RequestDelayError { next_request_time },
            ))) => {
                let now = Utc::now();
                if next_request_time > now {
                    let delay: TimeDelta = next_request_time - now;
                    warn!("Clearcut server request client to delay the upload. Retrying after {delay:?}.");
                    match delay.to_std() {
                        Ok(std_delay) => {
                            tokio::time::sleep(std_delay).await;
                        }
                        Err(e) => {
                            error!("Unexpected time conversion error: {e:?}, not retrying.");
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                error!("Failed to upload analytics events: {e:?}");
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/clearcut_telemetry_client_tests.rs"]
mod clearcut_telemetry_client_tests;
