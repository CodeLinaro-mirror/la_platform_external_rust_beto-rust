#![cfg(test)]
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

use analytics_logger::LogUploader;
use clearcut_logger::{log_uploader::ClearcutUploaderError, LogContext};
use log::debug;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct MockClearcutUploader {
    pub uploaded_logs: Arc<Mutex<Vec<u8>>>,
    pub uploaded_metadata: Arc<Mutex<Vec<LogContext>>>,
    pub results: Arc<Mutex<Vec<Result<(), ClearcutUploaderError>>>>,
    pub call_count: Arc<Mutex<usize>>,
}

impl MockClearcutUploader {
    pub fn new(result: Result<(), ClearcutUploaderError>) -> Self {
        Self::new_with_results(vec![result])
    }

    pub fn new_with_results(results: Vec<Result<(), ClearcutUploaderError>>) -> Self {
        Self {
            uploaded_logs: Arc::new(Mutex::new(Vec::new())),
            uploaded_metadata: Arc::new(Mutex::new(Vec::new())),
            results: Arc::new(Mutex::new(results)),
            call_count: Arc::new(Mutex::new(0)),
        }
    }

    pub fn call_count(&self) -> usize {
        *self.call_count.lock().unwrap()
    }
}

impl LogUploader for MockClearcutUploader {
    type UploadError = ClearcutUploaderError;
    type Metadata = LogContext;

    async fn upload_log_events(
        &mut self,
        log_events: Vec<u8>,
        metadata: Self::Metadata,
    ) -> Result<(), Self::UploadError> {
        debug!("MockClearcutUploader::upload_log_events called with {} bytes", log_events.len());
        self.uploaded_logs.lock().unwrap().extend(log_events);
        self.uploaded_metadata.lock().unwrap().push(metadata);
        let mut call_count = self.call_count.lock().unwrap();
        let results = self.results.lock().unwrap();
        let result = results.get(*call_count).unwrap_or(&Ok(())).clone();
        *call_count += 1;
        result
    }
}
