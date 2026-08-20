// Copyright 2022 Google LLC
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

//! Serialization and deserialization for Nearby Presence advertisements.
//!
//! See `tests/examples.rs` for some tests that show common
//! deserialization scenarios.

#![no_std]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic, dead_code)]

#[cfg(any(test, feature = "alloc"))]
extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

use core::fmt;
/// Re-export of the `strum` crate.
pub use strum;
/// Re-export of `tinyvec::ArrayVec`.
pub use tinyvec::ArrayVec;

use crate::buffer::AdvBuffer;
use crate::credential::matched::MatchedCredential;
use crate::v0::{
    deserialize::{
        deser_decrypt, deser_decrypt_fixed_format, deser_unencrypted_fixed_format,
        AdvertisementContents, EncryptedFixedFormatContents, UnencryptedFixedFormatContents,
    },
    MIN_BUFFER_CAPACITY,
};
use crate::{
    credential::book::CredentialBook,
    header::{FixedFormatType, V0AdvHeader},
};
use core::fmt::Debug;
use crypto_provider::CryptoProvider;
use deserialization_arena::DeserializationArena;

#[cfg(test)]
mod tests;

mod array_vec;
/// Buffer types for advertisement serialization and deserialization.
pub mod buffer;
/// Types for handling credentials.
pub mod credential;
/// Arena for zero-copy deserialization.
pub mod deserialization_arena;
/// Advertisement filtering logic.
pub mod filter;
/// Module for advertisement header.
pub mod header;
/// Helpers for UP advertisement parsing/serialization.
pub mod helpers;
/// Data shared between advertisement sections.
pub mod shared_data;
/// Types for Standard (v0) advertisements.
pub mod v0;
/// Canonical form of UP's service UUID.
///
/// Note that UUIDs are encoded in BT frames in little-endian order, so these bytes may need to be
/// reversed depending on the host BT API.
pub const UP_SVC_UUID: [u8; 2] = [0xFC, 0xF1];

/// Creates a default advertisement buffer allocated on the heap.
pub fn default_vec_buffer() -> buffer::VecBuffer {
    buffer::VecBuffer::new(MIN_BUFFER_CAPACITY)
}

/// Creates an advertisement buffer allocated on the stack.
pub fn stack_buffer<const N: usize>() -> buffer::StackBuffer<N> {
    buffer::StackBuffer::<N>::new()
}

/// Parse, deserialize, decrypt, and validate a complete UP advertisement (the entire contents of
/// the service data for the UP UUID).
pub fn deserialize_advertisement<'adv, 'cred, C, Buf, P>(
    arena: DeserializationArena<'adv, Buf>,
    adv: &'adv [u8],
    cred_book: &'cred C,
) -> Result<DeserializedAdvertisement<'adv, C::Matched>, AdvDeserializationError>
where
    C: CredentialBook<'cred>,
    Buf: AdvBuffer,
    P: CryptoProvider,
{
    let (remaining, header) =
        V0AdvHeader::parse(adv).map_err(|_e| AdvDeserializationError::VersionHeaderParseError)?;

    match header.fixed_format_type() {
        FixedFormatType::Encrypted => deser_decrypt_fixed_format::<C, Buf, P>(
            arena,
            cred_book,
            remaining,
            header.fixed_format_type(),
        )
        .map(DeserializedAdvertisement::EncryptedFixedFormat),
        FixedFormatType::Unencrypted => {
            deser_unencrypted_fixed_format::<Buf>(arena, remaining, header.fixed_format_type())
                .map(DeserializedAdvertisement::UnencryptedFixedFormat)
        }
        _ => deser_decrypt::<C, Buf, P>(arena, cred_book, remaining, header)
            .map(DeserializedAdvertisement::Standard),
    }
}

/// A deserialized UP advertisement.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeserializedAdvertisement<'adv, M: MatchedCredential> {
    /// A Standard advertisement.
    Standard(AdvertisementContents<'adv, M>),
    /// A Standard Encrypted Fixed Format advertisement (BLE legacy encrypted).
    EncryptedFixedFormat(EncryptedFixedFormatContents<M>),
    /// A Standard Unencrypted Fixed Format advertisement (BLE legacy unencrypted).
    UnencryptedFixedFormat(UnencryptedFixedFormatContents<'adv>),
}

impl<'adv, M: MatchedCredential> DeserializedAdvertisement<'adv, M> {
    /// Attempts to cast this deserialized advertisement into the `AdvertisementContents`
    /// variant. If the underlying advertisement is not Standard, this will instead return `None`.
    pub fn into_standard(self) -> Option<AdvertisementContents<'adv, M>> {
        match self {
            Self::Standard(x) => Some(x),
            _ => None,
        }
    }
    /// Attempts to cast this deserialized advertisement into the `EncryptedFixedFormatContents`
    /// variant. If the underlying advertisement is not fixed format, this will instead return `None`.
    pub fn into_encrypted_fixed_format(self) -> Option<EncryptedFixedFormatContents<M>> {
        match self {
            Self::EncryptedFixedFormat(x) => Some(x),
            _ => None,
        }
    }
    /// Attempts to cast this deserialized advertisement into the `UnencryptedFixedFormatContents`
    /// variant. If the underlying advertisement is not unencrypted fixed format, this will instead return `None`.
    pub fn into_unencrypted_fixed_format(self) -> Option<UnencryptedFixedFormatContents<'adv>> {
        match self {
            Self::UnencryptedFixedFormat(x) => Some(x),
            _ => None,
        }
    }
}

/// Errors that can occur during advertisement deserialization.
#[derive(PartialEq)]
pub enum AdvDeserializationError {
    /// The advertisement header could not be parsed
    VersionHeaderParseError,
    /// The advertisement content could not be parsed
    ParseError {
        /// Potentially hazardous details about deserialization errors. Read the documentation for
        /// [AdvDeserializationErrorDetailsHazmat] before using this field.
        details_hazmat: AdvDeserializationErrorDetailsHazmat,
    },
}

impl Debug for AdvDeserializationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdvDeserializationError::VersionHeaderParseError => {
                write!(f, "VersionHeaderParseError")
            }
            AdvDeserializationError::ParseError { .. } => write!(f, "ParseError"),
        }
    }
}

impl fmt::Display for AdvDeserializationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdvDeserializationError::VersionHeaderParseError => {
                write!(f, "VersionHeaderParseError")
            }
            AdvDeserializationError::ParseError { .. } => write!(f, "ParseError"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for AdvDeserializationError {}

/// Potentially hazardous details about deserialization errors. These error information can
/// potentially expose side-channel information about the plaintext of the advertisements and/or
/// the keys used to decrypt them. For any place that you avoid exposing the keys directly
/// (e.g. across FFIs, print to log, etc), avoid exposing these error details as well.
#[derive(PartialEq)]
pub enum AdvDeserializationErrorDetailsHazmat {
    /// Parsing the overall advertisement or DE structure failed
    AdvertisementDeserializeError,
    /// Non-identity DE contents must not be empty
    NoPublicDataElements,
}

// trivial Debug/Display that won't leak anything
impl Debug for AdvDeserializationErrorDetailsHazmat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AdvDeserializationErrorDetailsHazmat")
    }
}

impl fmt::Display for AdvDeserializationErrorDetailsHazmat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AdvDeserializationErrorDetailsHazmat")
    }
}

#[cfg(feature = "std")]
impl std::error::Error for AdvDeserializationErrorDetailsHazmat {}

/// DE length is out of range (e.g. > max DE size for actual Fixed, >127 for
/// Standard) or invalid for the relevant DE type.
#[derive(Debug, PartialEq, Eq)]
pub struct DeLengthOutOfRange;

pub(crate) mod private {
    /// A marker trait to prevent other crates from implementing traits that
    /// are intended to be only implemented internally.
    pub trait Sealed {}
}
