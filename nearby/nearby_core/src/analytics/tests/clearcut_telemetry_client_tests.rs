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

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use std::{error::Error, time::Duration};

use crate::analytics::clearcut_telemetry_client::ClearcutTelemetryClient;
use crate::analytics::clearcut_telemetry_client::{flush_logs, start};
use crate::analytics::telemetry_client::TelemetryClient;
use crate::analytics::tests::mock_clearcut_uploader::MockClearcutUploader;
use analytics_logger::AnalyticsLogger as ClearcutAnalyticsLogger;
use chrono::Utc;
use clearcut_logger::LogResponse;
use clearcut_logger::{
    clearcut_event::ClearcutEvent,
    log_buffer::in_memory_buffer::InMemoryBuffer,
    log_uploader::{ClearcutHTTPTransportError, ClearcutUploaderError},
};
use core_analytics_proto::PresenceClientLog;
use protobuf::Serialize;
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::test(start_paused = true)]
async fn test_not_upload_immediately() -> Result<(), Box<dyn Error>> {
    // 1. Set up mock server
    let mut server = mockito::Server::new_async().await;

    // 2. Mock the `/log` endpoint.
    let mock = server.mock("POST", "/log").with_status(200).create_async().await;

    // 2. Create the clearcut telemetry client
    let log_dir = tempfile::tempdir()?;
    let mut clearcut_telemetry_client = ClearcutTelemetryClient::new(
        Some(server.url() + "/log"),
        Some(Duration::from_secs(3600)),
        None,
        log_dir.path().to_path_buf(),
    )?;

    // 3. Send a log.
    let log = PresenceClientLog::new();
    clearcut_telemetry_client.log(log).await?;

    // 4. Allow server to process.
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 5. The mock server should not have received a request yet.
    assert!(!mock.matched_async().await);

    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_flush_on_buffer_full() -> Result<(), Box<dyn Error>> {
    // 1. Set up mock server
    let mut server = mockito::Server::new_async().await;

    // 2. Mock the `/log` endpoint.
    let log_response = LogResponse::new();
    let bytes = log_response.serialize()?;
    let mock = server
        .mock("POST", "/log")
        .with_status(200)
        .with_header("content-type", "application/x-protobuf")
        .with_body(bytes)
        .expect(1)
        .create_async()
        .await;

    // 2. Create the clearcut telemetry client
    let log_dir = tempfile::tempdir()?;
    let mut clearcut_telemetry_client = ClearcutTelemetryClient::new(
        Some(server.url() + "/log"),
        Some(Duration::from_secs(3600)),
        Some(200),
        log_dir.path().to_path_buf(),
    )?;

    // 3. Send 5 session. This should not trigger a flush yet.
    let mut log = PresenceClientLog::new();
    log.set_presence_version("0123456789");
    for _ in 0..5 {
        clearcut_telemetry_client.log(log.clone()).await?;
    }

    // 4. Give service time to process events.
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 5. The mock server should not have received a request yet.
    assert!(!mock.matched_async().await);

    // 6. Send more sessions to trigger flush due to buffer being full.
    for _ in 5..10 {
        clearcut_telemetry_client.log(log.clone()).await?;
    }

    // 7. Allow server to process.
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 8. The mock uploader should receive one request.
    mock.expect(1).assert_async().await;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_periodic_flush() -> Result<(), Box<dyn Error>> {
    // 1. Set up the analytic logger
    let uploader = MockClearcutUploader::new(Ok(()));
    let uploaded_logs = uploader.uploaded_logs.clone();
    let buffer = InMemoryBuffer::new(10, 10000);
    let clearcut_analytics_logger =
        Arc::new(Mutex::new(ClearcutAnalyticsLogger::new(buffer, uploader)));

    // 2. Send a log.
    {
        let mut logger_guard = clearcut_analytics_logger.lock().await;
        logger_guard.log(build_clearcut_event())?;
    }

    // 3. Start the periodic flush
    let flush_duration = Duration::from_millis(1000);
    let task_handle = start(clearcut_analytics_logger.clone(), flush_duration);

    // 4. The mock uploader should not have received a request yet.
    assert!(uploaded_logs.lock().unwrap().is_empty());

    // 5. Advance time to trigger periodic flush.
    tokio::time::sleep(flush_duration + Duration::from_millis(1000)).await;

    // 6. The mock uploader should receive one request.
    assert!(!uploaded_logs.lock().unwrap().is_empty());

    task_handle.abort();
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_flush_with_request_delay_error() -> Result<(), Box<dyn Error>> {
    // 1. Setup MockClearcutUploader to return an error with delay on the first call, and success on the second.
    let retry_delay = Duration::from_millis(2000);
    let uploader = MockClearcutUploader::new_with_results(vec![
        Err(ClearcutUploaderError::HTTPTransportError(
            ClearcutHTTPTransportError::RequestDelayError {
                next_request_time: Utc::now()
                    + chrono::Duration::milliseconds(retry_delay.as_millis() as i64),
            },
        )),
        Ok(()),
    ]);
    let uploader_call_count = uploader.call_count.clone();

    // 2. Set up the analytic logger
    let buffer = InMemoryBuffer::new(10, 200);
    let clearcut_analytics_logger =
        Arc::new(Mutex::new(ClearcutAnalyticsLogger::new(buffer, uploader)));

    // 3. Send a log
    {
        let mut logger_guard = clearcut_analytics_logger.lock().await;
        logger_guard.log(build_clearcut_event())?;
    }

    // 4. trigger a flush
    flush_logs(clearcut_analytics_logger.clone()).await;

    // 5. The uploader should have been called twice.
    assert_eq!(*uploader_call_count.lock().unwrap(), 2);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn test_flush_with_other_error() -> Result<(), Box<dyn Error>> {
    // 1. Setup MockClearcutUploader to return a permission error on the first call, and success on the second.
    let uploader = MockClearcutUploader::new_with_results(vec![
        Err(ClearcutUploaderError::HTTPTransportError(
            ClearcutHTTPTransportError::PermissionDenied {},
        )),
        Ok(()),
    ]);
    let uploader_call_count = uploader.call_count.clone();

    // 2. Set up the analytic logger
    let buffer = InMemoryBuffer::new(10, 200);
    let clearcut_analytics_logger =
        Arc::new(Mutex::new(ClearcutAnalyticsLogger::new(buffer, uploader)));

    // 3. Send a log
    {
        let mut logger_guard = clearcut_analytics_logger.lock().await;
        logger_guard.log(build_clearcut_event())?;
    }

    // 4. trigger a flush
    flush_logs(clearcut_analytics_logger.clone()).await;

    // 5. The uploader should have been called once.
    assert_eq!(*uploader_call_count.lock().unwrap(), 1);
    Ok(())
}

fn build_clearcut_event() -> ClearcutEvent {
    let mut log = PresenceClientLog::new();
    log.set_presence_version("0123456789");
    ClearcutEvent::new(
        log.serialize().unwrap_or_default(),
        Vec::new(),
        None,
        None,
        None,
        false,
        Vec::new(),
    )
}
