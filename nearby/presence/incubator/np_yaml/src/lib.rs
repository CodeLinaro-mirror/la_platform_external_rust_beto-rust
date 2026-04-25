// Copyright 2023 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Serialization and deserialization to/from YAML for Nearby Presence advertisements.
//!
//! For information about the YAML format, see the [`crate::parser::Advertisement`] struct's
//! documentation.

#![allow(dead_code)]

mod boxes;
pub mod checker;
pub mod context;
mod credential_resolution;
pub mod errors;
mod extended_boxes;
mod legacy_boxes;
pub mod parser;
pub mod serialization;

use crate::boxes::BroadcastCredential;
use crate::checker::check_advertisement;
use crate::errors::{InvalidAdvertisementError, NotASingleAdvertisementError};
use crate::serialization::{serialize_advertisement, SerializedAdvertisement};
use crypto_provider::*;
use log::error;

#[cfg(test)]
mod tests;

/// Attempts to load a single advertisement from the passed file path.
/// No semantic validation is performed, only syntactic validation.
pub fn load_advertisement_from_file(file_path: &str) -> anyhow::Result<parser::Advertisement> {
    let yaml_string = std::fs::read_to_string(file_path)?;
    let mut advertisements: Vec<parser::Advertisement> = serde_yaml::from_str(&yaml_string)?;
    if advertisements.len() == 1 {
        Ok(advertisements.pop().unwrap())
    } else {
        Err(NotASingleAdvertisementError {
            num_advertisements: advertisements.len(),
            file_path: file_path.to_string(),
        }
        .into())
    }
}

/// Checks and attempts to serialize the given advertisement. Similar to
/// [`try_serialize_advertisement_print_errors`], but returns errors instead of
/// printing them out.
pub fn try_serialize_advertisement<C: CryptoProvider>(
    advertisement: parser::Advertisement,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> anyhow::Result<serialization::SerializedAdvertisement> {
    // First, check the advertisement for errors
    check_advertisement(
        advertisement,
        |checked_advertisement| {
            serialize_advertisement::<C>(checked_advertisement, broadcast_creds)
        },
        |_advertisement, errors| Err(anyhow::anyhow!("{errors:#?}")),
    )
}

/// Checks and attempts to serialize the given advertisement. If the
/// advertisement is invalid, all checker-related errors will be logged at the
/// [`log::error`] level, and the blanket [`InvalidAdvertisementError`] will be
/// raised by this method. If you need more precise control over
/// reporting/managing errors, see [`checker::check_advertisement`].
pub fn try_serialize_advertisement_print_errors<C: CryptoProvider>(
    advertisement: parser::Advertisement,
    broadcast_creds: impl Iterator<Item = BroadcastCredential>,
) -> Result<SerializedAdvertisement, InvalidAdvertisementError> {
    try_serialize_advertisement::<C>(advertisement, broadcast_creds).map_err(|e| {
        error!("{e:?}");
        InvalidAdvertisementError
    })
}

/// Helper which filters out non-broadcast credentials from
/// a collection of credentials given as `np_creds_interchange::Credentials`.
pub fn broadcast_creds_from_interchange_format(
    creds: np_creds_interchange::Credentials,
) -> impl Iterator<Item = BroadcastCredential> {
    creds.cred_list.into_iter().filter_map(|cred| match cred.data {
        np_creds_interchange::CredentialVariant::BroadcastCred(data) => {
            Some(BroadcastCredential { data, vendor_info: cred.vendor_info })
        }
        _ => None,
    })
}
