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
use crate::connection::endpoint::protocol::IncomingTransferEvent;
use crate::{
    FilePayload, IncomingPayloadType, IncomingTransferState, Payload, PayloadContent, PayloadId,
};
use http3::{BodyReader, Headers};
use log::warn;
use rand::Rng;
use std::path::PathBuf;
use tokio::fs::{create_dir_all, File as TokioFile};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

const MAX_PROGRESS_UPDATES: usize = 200;

#[derive(Clone)]
pub(crate) struct UpReceiverManager {
    received_files_base_path: PathBuf,
}

impl UpReceiverManager {
    pub(crate) fn new(received_files_base_path: PathBuf) -> Self {
        Self { received_files_base_path }
    }

    /// Handles an incoming HTTP request.
    ///
    /// This method processes the request body (if present), such as receiving a file or bytes.
    /// It is intended to be called in a spawned task to avoid blocking the main server loop,
    /// as it will await the completion of the transfer before returning.
    pub(crate) async fn handle_request(
        &self,
        headers: &Headers,
        body_reader: Option<BodyReader>,
        sender: mpsc::Sender<IncomingTransferEvent>,
    ) -> u16 {
        log::info!("UpReceiverManager: Handling incoming request");
        let payload_id_str = headers.get(HEADER_PAYLOAD_ID).and_then(|v| v.first());
        if let Some(id_str) = payload_id_str {
            if let Ok(id_val) = id_str.parse::<u64>() {
                let payload_id = PayloadId(id_val);
                log::info!("UpReceiverManager: Parsed PayloadId: {payload_id:?}");
                let file_name = headers.get(HEADER_FILE_NAME).and_then(|v| v.first());
                let parent_folder = headers.get(HEADER_PARENT_FOLDER).and_then(|v| v.first());
                let content_length = headers.get(HEADER_CONTENT_LENGTH).and_then(|v| v.first());
                let size: u64 = content_length.and_then(|v| v.parse().ok()).unwrap_or(0);

                if let Some(file_name) = file_name {
                    self.handle_file_transfer(
                        payload_id,
                        file_name,
                        parent_folder,
                        size,
                        body_reader,
                        sender,
                    )
                    .await
                } else {
                    self.handle_byte_transfer(payload_id, body_reader, sender).await
                }
            } else {
                warn!("Invalid PayloadId");
                400
            }
        } else {
            warn!("Missing PayloadId");
            400
        }
    }

    async fn resolve_unique_file_path(
        base_path: &std::path::Path,
        file_name: &str,
    ) -> (PathBuf, String) {
        let mut file_path = base_path.join(file_name);
        let mut final_file_name = file_name.to_string();

        // Check if file exists and rename if necessary to avoid overwriting (and permission errors on Android)
        if tokio::fs::metadata(&file_path).await.is_ok() {
            log::info!("UpReceiverManager: File {file_path:?} exists, trying to rename...");
            let file_stem = std::path::Path::new(file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(file_name);
            let extension = std::path::Path::new(file_name).extension().and_then(|s| s.to_str());

            let mut renamed = false;
            for i in 1..100 {
                let new_name = if let Some(ext) = extension {
                    format!("{file_stem} ({i}).{ext}")
                } else {
                    format!("{file_stem} ({i})")
                };
                let new_path = base_path.join(&new_name);
                if tokio::fs::metadata(&new_path).await.is_err() {
                    file_path = new_path;
                    final_file_name = new_name;
                    renamed = true;
                    break;
                }
            }

            if !renamed {
                let random_suffix: u32 = rand::thread_rng().gen();
                let new_name = if let Some(ext) = extension {
                    format!("{file_stem}_{random_suffix}.{ext}")
                } else {
                    format!("{file_stem}_{random_suffix}")
                };
                file_path = base_path.join(&new_name);
                final_file_name = new_name;
                log::warn!("UpReceiverManager: Could not find available numbered filename, using random suffix: {final_file_name}");
            }
        }
        (file_path, final_file_name)
    }

    async fn handle_file_transfer(
        &self,
        payload_id: PayloadId,
        file_name: &str,
        parent_folder: Option<&String>,
        size: u64,
        body_reader: Option<BodyReader>,
        sender: mpsc::Sender<IncomingTransferEvent>,
    ) -> u16 {
        log::info!(
            "UpReceiverManager: Handling file transfer for PayloadId: {payload_id:?}, file: {file_name}, size: {size}"
        );

        let mut base_path = self.received_files_base_path.clone();
        if let Some(parent) = parent_folder {
            base_path.push(parent);
        }

        if let Err(e) = create_dir_all(&base_path).await {
            warn!("UpReceiverManager: Failed to create directory {base_path:?}: {e}");
            return 500;
        }

        let (file_path, final_file_name) =
            Self::resolve_unique_file_path(&base_path, file_name).await;
        log::info!("UpReceiverManager: Final file path: {file_path:?}");

        let file_payload = FilePayload::FromPath {
            file_name: final_file_name.clone(),
            parent_folder: parent_folder.cloned(),
            size: size as usize,
            offset: 0,
        };
        let payload = Payload::new(payload_id, PayloadContent::File(file_payload), false);

        let _ = sender
            .send(IncomingTransferEvent::TransferStart(
                payload_id,
                IncomingPayloadType::File {
                    offset: 0,
                    file_name: final_file_name,
                    parent_folder: parent_folder.cloned(),
                    size: size as usize,
                },
            ))
            .await;

        if let Some(mut reader) = body_reader {
            log::info!("UpReceiverManager: Creating file at {file_path:?}");
            match TokioFile::create(&file_path).await {
                Ok(mut file) => {
                    let mut buf = vec![0u8; 64 * 1024]; // 64KB buffer
                    let mut received_size: u64 = 0;
                    let mut last_progress_percent: u8 = 0;

                    // Read from body stream in a loop until EOF.
                    // This blocks the async task until the full file is received.
                    // Progress events are sent periodically.
                    loop {
                        match reader.read(&mut buf).await {
                            Ok(0) => {
                                log::info!(
                                    "UpReceiverManager: EOF reached. Total bytes received: {received_size} / {size}"
                                );
                                break; // EOF
                            }
                            Ok(n) => {
                                let chunk = if let Some(c) = buf.get(..n) {
                                    c
                                } else {
                                    warn!("Read returned {n} bytes which exceeds buffer size");
                                    return 500;
                                };
                                if let Err(e) = file.write_all(chunk).await {
                                    warn!("Failed to write to file {file_path:?}: {e}");
                                    return 500;
                                }
                                received_size += n as u64;

                                if size > 0 {
                                    let current_progress = ((received_size * 100) / size) as u8;
                                    if (current_progress > last_progress_percent
                                        && current_progress <= 100)
                                        && (current_progress == 100
                                            || current_progress - last_progress_percent
                                                >= (100 / MAX_PROGRESS_UPDATES) as u8)
                                    {
                                        if sender
                                            .send(IncomingTransferEvent::TransferEvent(
                                                payload_id,
                                                IncomingTransferState::Transferring {
                                                    bytes_received: received_size as usize,
                                                },
                                            ))
                                            .await
                                            .is_err()
                                        {
                                            warn!("UpReceiverManager: Failed to send progress update. Receiver closed?");
                                        }
                                        last_progress_percent = current_progress;
                                    }
                                }
                            }
                            Err(e) => {
                                warn!("Error reading body for file {file_path:?}: {e}");
                                return 400;
                            }
                        }
                    }
                    if let Err(e) = file.flush().await {
                        warn!("Failed to flush file {file_path:?}: {e}");
                        return 500;
                    }

                    log::info!(
                        "UpReceiverManager: File transfer complete for PayloadId: {payload_id:?}"
                    );
                    if let Err(e) = sender
                        .send(IncomingTransferEvent::TransferEvent(
                            payload_id,
                            IncomingTransferState::PayloadReceived { payload },
                        ))
                        .await
                    {
                        warn!("UpReceiverManager: Failed to send PayloadReceived event: {e}");
                    }
                    200
                }
                Err(e) => {
                    warn!("Failed to create file: {file_path:?}, error: {e}");
                    500
                }
            }
        } else {
            warn!("No body reader for file transfer");
            400
        }
    }

    async fn handle_byte_transfer(
        &self,
        payload_id: PayloadId,
        body_reader: Option<BodyReader>,
        sender: mpsc::Sender<IncomingTransferEvent>,
    ) -> u16 {
        log::info!("UpReceiverManager: Handling byte transfer for PayloadId: {payload_id:?}");
        let _ = sender
            .send(IncomingTransferEvent::TransferStart(
                payload_id,
                IncomingPayloadType::Bytes { total_bytes: 0 },
            ))
            .await;

        if let Some(mut reader) = body_reader {
            let mut content = Vec::new();
            if let Err(e) = reader.read_to_end(&mut content).await {
                warn!("Error reading byte body: {e}");
                return 400;
            }
            let payload = Payload::new(payload_id, PayloadContent::Bytes(content), false);

            log::info!("UpReceiverManager: Byte transfer complete for PayloadId: {payload_id:?}");
            if let Err(e) = sender
                .send(IncomingTransferEvent::TransferEvent(
                    payload_id,
                    IncomingTransferState::PayloadReceived { payload },
                ))
                .await
            {
                warn!("UpReceiverManager: Failed to send PayloadReceived event: {e}");
            }
            200
        } else {
            // Treat empty body as empty bytes? Or error?
            // Existing logic implied empty body -> empty content.
            // But if no reader, we can't read.
            // Just complete it immediately.
            let payload = Payload::new(payload_id, PayloadContent::Bytes(Vec::new()), false);
            if let Err(e) = sender
                .send(IncomingTransferEvent::TransferEvent(
                    payload_id,
                    IncomingTransferState::PayloadReceived { payload },
                ))
                .await
            {
                warn!("UpReceiverManager: Failed to send PayloadReceived event: {e}");
            }
            200
        }
    }
}
