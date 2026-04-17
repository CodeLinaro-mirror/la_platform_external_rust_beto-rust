// Copyright 2023 Google LLC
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
#![allow(clippy::expect_used)]
#![allow(unsafe_code)]
#![cfg(target_os = "android")]

use crate::file_based_storage::FileBasedStorageError;
use crate::raw_fd_provider::{DefaultRawFdProvider, OpenMode, RawFdProvider};
use crate::{
    value_variant::values::Token, Key, PreferenceKeyValueStorage, StorageError, ValueType,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, RwLock},
};

use std::{fs::File, io::Write, os::unix::io::FromRawFd};

/// File based storage implementation for Android.
pub struct FileBasedStorageImpl {
    file_path: PathBuf,
    raw_fd_provider: Arc<dyn RawFdProvider>,
    cache: RwLock<Option<HashMap<String, serde_json::Value>>>,
}

impl PreferenceKeyValueStorage for FileBasedStorageImpl {
    fn set<K: Key>(&self, value: K::Value) -> Result<(), StorageError> {
        let mut cache_write = self.cache.write().expect("Cache RwLock should not be poisoned");
        let mut map = if let Some(map) = cache_write.as_ref() {
            map.clone()
        } else {
            match self.get_bytes_locked() {
                Ok(json_bytes) => serde_json::from_slice(&json_bytes)
                    .map_err(|_| StorageError::SerializationFailure)?,
                Err(FileBasedStorageError::FileDoesNotExist) => HashMap::new(),
                Err(e) => return Err(StorageError::FileBasedStorageError(e.to_string())),
            }
        };

        let final_value = value.to_value(Token);
        if let Some(existing_value) = map.get(K::KEY) {
            if existing_value == &final_value {
                // Prime the cache if it was empty, even if the value matches
                if cache_write.is_none() {
                    *cache_write = Some(map);
                }
                return Ok(());
            }
        }
        let _ = map.insert(K::KEY.to_string(), final_value);
        let new_bytes = serde_json::to_vec(&map).map_err(|_| StorageError::SerializationFailure)?;

        // Atomic write via temp file
        self.set_bytes_atomic(new_bytes)
            .map_err(|e| StorageError::FileBasedStorageError(e.to_string()))?;

        // Update cache
        *cache_write = Some(map);

        Ok(())
    }

    fn get<K: Key>(&self) -> Option<K::Value> {
        let cache_read = self.cache.read().expect("Cache RwLock should not be poisoned");
        if let Some(map) = cache_read.as_ref() {
            return map.get(K::KEY).and_then(|v| K::Value::try_from_value(v.clone(), Token).ok());
        }
        drop(cache_read);

        let json_bytes = self.get_bytes_locked().ok()?;
        let map: HashMap<String, serde_json::Value> = serde_json::from_slice(&json_bytes).ok()?;

        // Prime cache
        let mut cache_write = self.cache.write().ok()?;
        *cache_write = Some(map.clone());

        map.get(K::KEY).and_then(|v| K::Value::try_from_value(v.clone(), Token).ok())
    }
}

#[allow(unused)]
impl FileBasedStorageImpl {
    /// Creates a new file-based storage implementation with a default FD provider.
    pub fn new(file_path: PathBuf) -> Self {
        Self {
            file_path,
            raw_fd_provider: Arc::new(DefaultRawFdProvider),
            cache: RwLock::new(None),
        }
    }

    /// Creates a new file-based storage implementation with a RawFdProvider.
    pub fn new_with_adapter(file_path: PathBuf, raw_fd_provider: Arc<dyn RawFdProvider>) -> Self {
        Self { file_path, raw_fd_provider, cache: RwLock::new(None) }
    }

    fn set_bytes_atomic(&self, data: Vec<u8>) -> Result<(), FileBasedStorageError> {
        let temp_path = self.get_temp_path()?;

        // 1. Write to the temporary file
        let fd = futures::executor::block_on(
            self.raw_fd_provider.get_raw_fd(&temp_path, OpenMode::Write),
        )
        .map_err(|err| {
            log::error!("Failed to obtain FD for temp data file: {err}");
            FileBasedStorageError::from(err)
        })?;
        // SAFETY: `fd` is a valid, open file descriptor uniquely provided by `raw_fd_provider`.
        // `File::from_raw_fd` safely takes ownership of this descriptor. No other part of
        // the code retains or uses the raw descriptor after this point.
        let mut temp_writer = unsafe { File::from_raw_fd(fd) };
        temp_writer.write_all(&data).map_err(|err| {
            log::error!("Failed to write to temp data file: {err}");
            FileBasedStorageError::from(err)
        })?;
        temp_writer.sync_all().map_err(FileBasedStorageError::from)?;

        // 2. Rename temp file to primary file
        std::fs::rename(&temp_path, &self.file_path).map_err(|err| {
            log::error!("Failed to rename temp file to primary file: {err}");
            FileBasedStorageError::from(err)
        })?;

        Ok(())
    }

    fn get_bytes_locked(&self) -> Result<Vec<u8>, FileBasedStorageError> {
        self.attempt_load().map_err(|err| {
            log::error!("Failed to load data: {err}");
            err
        })
    }

    fn attempt_load(&self) -> Result<Vec<u8>, FileBasedStorageError> {
        log::debug!("Attempting to load file_path: {:?}", &self.file_path);

        let mut file_bytes = Vec::new();
        if let Ok(fd) = futures::executor::block_on(
            self.raw_fd_provider.get_raw_fd(&self.file_path, OpenMode::Read),
        ) {
            // SAFETY: `fd` is a valid, open file descriptor uniquely provided by `raw_fd_provider`.
            // `File::from_raw_fd` safely takes ownership of this descriptor, ensuring it is
            // properly closed when `reader` is dropped at the end of this block.
            let mut reader = unsafe { File::from_raw_fd(fd) };
            use std::io::Read;
            match reader.read_to_end(&mut file_bytes) {
                Ok(_) => return Ok(file_bytes),
                Err(e) => {
                    log::warn!("Failed reading primary data file: {e}");
                }
            }
        } else {
            log::warn!("Primary data file FD not accessible.");
        }

        log::warn!("Could not load data file, trying backup.");
        self.restore_from_backup()
    }

    fn restore_from_backup(&self) -> Result<Vec<u8>, FileBasedStorageError> {
        let backup_path = self.get_backup_path()?;

        log::info!("Attempting to read from backup data.");
        let mut backup_bytes = Vec::new();
        let fd = futures::executor::block_on(
            self.raw_fd_provider.get_raw_fd(&backup_path, OpenMode::Read),
        )
        .map_err(|_| FileBasedStorageError::FileDoesNotExist)?;
        // SAFETY: `fd` is a valid, open file descriptor uniquely provided by `raw_fd_provider`.
        // `File::from_raw_fd` safely takes ownership of this descriptor. The resulting
        // `File` object will correctly close the descriptor when it goes out of scope.
        let mut backup_reader = unsafe { File::from_raw_fd(fd) };
        use std::io::Read;
        let _ =
            backup_reader.read_to_end(&mut backup_bytes).map_err(FileBasedStorageError::from)?;
        Ok(backup_bytes)
    }

    fn get_backup_path(&self) -> Result<PathBuf, FileBasedStorageError> {
        let parent_dir = self.file_path.parent().ok_or(FileBasedStorageError::InvalidFilePath)?;
        let file_stem = self
            .file_path
            .file_stem()
            .ok_or(FileBasedStorageError::InvalidFilePath)?
            .to_string_lossy();
        let extension = self
            .file_path
            .extension()
            .ok_or(FileBasedStorageError::InvalidFilePath)?
            .to_string_lossy();

        Ok(parent_dir.join(format!("{file_stem}_backup.{extension}")))
    }

    fn get_temp_path(&self) -> Result<PathBuf, FileBasedStorageError> {
        let parent_dir = self.file_path.parent().ok_or(FileBasedStorageError::InvalidFilePath)?;
        let file_stem = self
            .file_path
            .file_stem()
            .ok_or(FileBasedStorageError::InvalidFilePath)?
            .to_string_lossy();
        let extension = self
            .file_path
            .extension()
            .ok_or(FileBasedStorageError::InvalidFilePath)?
            .to_string_lossy();

        Ok(parent_dir.join(format!("{file_stem}_tmp.{extension}")))
    }
}
