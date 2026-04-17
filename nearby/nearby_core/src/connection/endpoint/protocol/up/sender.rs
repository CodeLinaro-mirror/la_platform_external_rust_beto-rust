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

use super::messages::{
    HEADER_CONTENT_LENGTH, HEADER_FILE_NAME, HEADER_PARENT_FOLDER, HEADER_PAYLOAD_ID,
};
use crate::connection::endpoint::protocol::up::protocol::SharedHttpClient;
use crate::{FilePayload, OutgoingTransferState, Payload, PayloadContent, PayloadId};
use http3::{BodyReader, Content, Headers, HttpRequest, Method, ProgressReader};
use log::{error, warn};
#[cfg(unix)]
use std::os::unix::io::FromRawFd;
#[cfg(windows)]
use std::os::windows::io::FromRawHandle;
use tokio::fs::File as TokioFile;
use tokio::io::AsyncSeekExt;
use tokio::sync::broadcast;

const MAX_PROGRESS_UPDATES: usize = 200;

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum PayloadError {
    WriteError(String),
    FileCloneError(std::io::Error),
    FileReadError(std::io::Error),
    FileSeekError(std::io::Error),
    UnsupportedType,
}

pub(crate) struct UpPayloadSender {
    client: SharedHttpClient,
    payload: Payload,
    progress_sender: broadcast::Sender<(PayloadId, OutgoingTransferState)>,
    uri: String,
}

impl UpPayloadSender {
    pub(crate) fn new(
        client: SharedHttpClient,
        payload: Payload,
        progress_sender: broadcast::Sender<(PayloadId, OutgoingTransferState)>,
        uri: String,
    ) -> Self {
        Self { client, payload, progress_sender, uri }
    }

    pub(crate) async fn send(self) {
        let payload_id = self.payload.id();
        log::info!(
            "UpPayloadSender: Starting send for payload_id: {:?}, uri: {}",
            payload_id,
            self.uri
        );
        let mut headers = Headers::new();
        headers.append(HEADER_PAYLOAD_ID, &payload_id.0.to_string());

        let (body_content, size) = match self.create_body_for_payload().await {
            Ok((c, s)) => {
                log::info!(
                    "UpPayloadSender: Body created successfully for payload_id: {payload_id:?}, size: {s}"
                );
                (c, s)
            }
            Err(e) => {
                error!("Failed to create body for payload: {e:?}");
                let _ =
                    self.progress_sender.send((payload_id, OutgoingTransferState::TransferFailed));
                return;
            }
        };

        if let PayloadContent::File(file_payload) = self.payload.content() {
            let file_name = match file_payload {
                FilePayload::FromFd { file_name, .. } => file_name.clone(),
                FilePayload::FromPath { file_name, .. } => file_name.clone(),
            };
            headers.append(HEADER_FILE_NAME, &file_name);
            headers.append(HEADER_CONTENT_LENGTH, &size.to_string());

            if let FilePayload::FromPath { parent_folder: Some(parent), .. } = file_payload {
                headers.append(HEADER_PARENT_FOLDER, parent);
            }
        }

        let req =
            HttpRequest { method: Method::Post, uri: self.uri, headers, body: Some(body_content) };

        let _ = self
            .progress_sender
            .send((payload_id, OutgoingTransferState::Transferring { bytes_sent: 0 }));

        log::info!("UpPayloadSender: Sending HTTP request for payload_id: {payload_id:?}");
        let client = {
            let lock = self.client.lock().await;
            lock.client.clone()
        };
        match client.request(req).await {
            Ok(_) => {
                log::info!(
                    "UpPayloadSender: HTTP request completed successfully for payload_id: {payload_id:?}"
                );
                let _ = self
                    .progress_sender
                    .send((payload_id, OutgoingTransferState::TransferComplete));
            }
            Err(e) => {
                error!("Failed to send payload: {e:?}");
                let _ =
                    self.progress_sender.send((payload_id, OutgoingTransferState::TransferFailed));
            }
        }
    }

    #[allow(unsafe_code)]
    async fn create_body_for_payload(&self) -> Result<(Content, u64), PayloadError> {
        let payload_id = self.payload.id();
        log::info!("UpPayloadSender: Creating body for payload_id: {payload_id:?}");
        match self.payload.content() {
            PayloadContent::Bytes(bytes) => {
                let len = bytes.len() as u64;
                log::info!("UpPayloadSender: Payload content is Bytes, len: {len}");
                Ok((Content::Bytes(bytes.clone()), len))
            }
            PayloadContent::File(file_payload) => {
                log::info!("UpPayloadSender: Payload content is File");
                let (file, size, offset) = match file_payload {
                    FilePayload::FromFd { fd, size, .. } => {
                        let std_file = if *fd >= 0 {
                            // SAFETY: FD is provided by the client.
                            unsafe {
                                #[cfg(unix)]
                                {
                                    // TODO: try std::fs::File::open(format!("/dev/fd/{}", *fd) to avoid unsafe for unix path
                                    std::fs::File::from_raw_fd(*fd)
                                }
                                #[cfg(windows)]
                                {
                                    std::fs::File::from_raw_handle(*fd as *mut std::ffi::c_void)
                                }
                            }
                        } else {
                            return Err(PayloadError::WriteError("Invalid FD".to_string()));
                        };
                        let manually_dropped_file = std::mem::ManuallyDrop::new(std_file);
                        let cloned_file = manually_dropped_file.try_clone().map_err(|e| {
                            warn!("Failed to clone ManuallyDrop<File>: {e}");
                            PayloadError::FileCloneError(e)
                        })?;
                        (TokioFile::from_std(cloned_file), *size as u64, 0)
                    }
                    FilePayload::FromPath { file_name, parent_folder, size, offset } => {
                        let mut file_path =
                            parent_folder.clone().map(std::path::PathBuf::from).unwrap_or_default();
                        file_path.push(file_name);
                        let file = match std::fs::File::open(&file_path) {
                            Ok(file) => file,
                            Err(e) => {
                                warn!("Failed to open file {}: {}", file_path.display(), e);
                                return Err(PayloadError::FileReadError(e));
                            }
                        };
                        (TokioFile::from_std(file), *size as u64, *offset as u64)
                    }
                };

                let mut file = file;
                if offset > 0 {
                    let _ = file.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| {
                        warn!("Failed to seek to offset {offset}: {e}");
                        PayloadError::FileSeekError(e)
                    })?;
                }

                let mut last_progress_percent = 0;
                let total_size = size;
                let sender = self.progress_sender.clone();

                let progress_reader = ProgressReader::new(file, move |bytes_read| {
                    let current_size = bytes_read;
                    // Log every ~1MB or on completion to avoid spam
                    if current_size % (1024 * 1024) == 0 || current_size == total_size {
                        log::debug!(
                            "UpPayloadSender: ProgressReader bytes_read: {current_size} / {total_size}"
                        );
                    }

                    if total_size == 0 {
                        return;
                    }
                    let current_progress = ((current_size * 100) / total_size) as u8;
                    if (current_progress > last_progress_percent && current_progress <= 100)
                        && (current_progress == 100
                            || current_progress - last_progress_percent
                                >= (100 / MAX_PROGRESS_UPDATES) as u8)
                    {
                        // Only send Transferring events from the reader.
                        // TransferComplete is handled when the request future completes.
                        let state = OutgoingTransferState::Transferring {
                            bytes_sent: current_size as usize,
                        };
                        let _ = sender.send((payload_id, state));
                        last_progress_percent = current_progress;
                    }
                });

                Ok((Content::File(BodyReader(Box::pin(progress_reader))), size))
            }
            _ => Err(PayloadError::UnsupportedType),
        }
    }
}
