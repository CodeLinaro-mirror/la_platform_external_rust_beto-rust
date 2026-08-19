// Copyright 2026 Google LLC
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

#![cfg(any(feature = "alloc", test))]

use crate::buffer::VecBuffer;
use crate::credential::book::{CredentialBookBuilder, PrecalculatedOwnedCredentialBookWithId};
use crate::credential::matched::MatchedCredentialWithId;
use crate::default_vec_buffer;
use crate::deserialize_advertisement;
use crate::shared_data::DeviceType;
use crate::v0::data_elements::{DeviceInformationDataElement, PublicKeysDataElement};
use crate::v0::de_type::HasDEType;
use crate::v0::deserialize::data_element::DeserializedDataElement;
use crate::v0::deserialize::Section;
use crate::DeserializedAdvertisement;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use crypto_provider::CryptoProvider;
use thiserror::Error;

/// Errors raised when parsing a URI advertisement payload.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum UriPayloadParseError {
    /// Failed to deserialize Standard advertisement structure.
    #[error("Failed to deserialize Standard advertisement structure")]
    DeserializationError,
    /// Invalid URI payload format (e.g. wrong number of sections, corrupted elements).
    #[error("Invalid URI payload format")]
    InvalidFormat,
    /// Public keys data element not found in payload.
    #[error("Public keys data element not found in payload")]
    MissingPublicKey,
}

/// Contents of a parsed Standard URI advertisement payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUriPayload {
    /// The public keys contained in the payload.
    pub public_keys: PublicKeysDataElement,
    /// The device name contained in the payload, if any.
    pub device_name: Option<String>,
    /// The device type contained in the payload, if any.
    pub device_type: Option<DeviceType>,
}

/// Specialized parser for Standard URI advertisement payloads.
pub struct UriPayloadAdvParser;

impl UriPayloadAdvParser {
    /// Parses a raw URI advertisement payload, enforcing Standard URI payload rules and extracting the keys and optional device info.
    pub fn parse_payload<C: CryptoProvider>(
        payload: &[u8],
    ) -> Result<ParsedUriPayload, UriPayloadParseError> {
        // 1. Setup empty credential book and deserialization arena
        let credential_book =
            Arc::new(CredentialBookBuilder::build_precalculated_owned_book_with_id::<C>([], []));
        let mut buffer = default_vec_buffer();
        let arena = crate::deserialization_arena!(&mut buffer);

        // 2. Parse advertisement
        let adv = match deserialize_advertisement::<
            PrecalculatedOwnedCredentialBookWithId<MatchedCredentialWithId<Vec<u8>>>,
            VecBuffer,
            C,
        >(arena, payload, &*credential_book)
        .map_err(|_| UriPayloadParseError::DeserializationError)?
        {
            DeserializedAdvertisement::Standard(adv_contents) => adv_contents,
            _ => return Err(UriPayloadParseError::InvalidFormat),
        };

        // 3. Enforce strict Uri payload constraints: exactly 1 valid section
        if adv.sections().len() != 1 || adv.invalid_sections_count() > 0 {
            return Err(UriPayloadParseError::InvalidFormat);
        }
        let section = adv.sections().next().ok_or(UriPayloadParseError::InvalidFormat)?;

        // 4. Search for the PublicKeysDataElement and DeviceInformationDataElement
        let mut public_keys = None;
        let mut device_name = None;
        let mut device_type = None;
        for de_res in section.iter_data_elements() {
            let de = de_res.map_err(|_| UriPayloadParseError::InvalidFormat)?;
            if de.de_type() == PublicKeysDataElement::DE_TYPE {
                public_keys = Some(
                    PublicKeysDataElement::try_deserialize(None, de.contents())
                        .map_err(|_| UriPayloadParseError::InvalidFormat)?,
                );
            } else if de.de_type() == DeviceInformationDataElement::DE_TYPE {
                let de_info = DeviceInformationDataElement::try_deserialize(None, de.contents())
                    .map_err(|_| UriPayloadParseError::InvalidFormat)?;
                device_name = de_info.name.map(String::from);
                device_type = Some(de_info.device_type);
            }
        }

        let public_keys = public_keys.ok_or(UriPayloadParseError::MissingPublicKey)?;
        Ok(ParsedUriPayload { public_keys, device_name, device_type })
    }
}
