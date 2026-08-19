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

use crate::default_vec_buffer;
use crate::v0::data_elements::{DeviceInformationDataElement, PublicKeysDataElement};
use crate::v0::serialize::{AdvBuilder, UnencryptedSectionEncoder};
use alloc::vec::Vec;
use crypto_provider::CryptoProvider;
use thiserror::Error;

/// Errors raised when building a URI advertisement payload.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum UriPayloadBuildError {
    /// Failed to create unencrypted section.
    #[error("Failed to create unencrypted section")]
    AddSectionError,
    /// Failed to add Public Keys data element.
    #[error("Failed to add Public Keys data element")]
    AddDeError,
}

/// Specialized builder for Standard URI advertisement payloads.
pub struct UriPayloadAdvBuilder;

impl UriPayloadAdvBuilder {
    /// Builds a Standard URI advertisement payload containing the public keys and optional device info.
    pub fn build_payload<C: CryptoProvider>(
        public_keys_de: &PublicKeysDataElement,
        device_info_de: Option<&DeviceInformationDataElement<'_>>,
    ) -> Result<Vec<u8>, UriPayloadBuildError> {
        let buffer = default_vec_buffer();
        let mut adv_builder = AdvBuilder::new_unsalted(buffer);

        let mut section = adv_builder
            .section_builder(UnencryptedSectionEncoder)
            .map_err(|_| UriPayloadBuildError::AddSectionError)?;

        section.add_de(public_keys_de).map_err(|_| UriPayloadBuildError::AddDeError)?;

        if let Some(de) = device_info_de {
            section.add_de(de).map_err(|_| UriPayloadBuildError::AddDeError)?;
        }

        section.add_to_advertisement::<C>();

        Ok(adv_builder.into_advertisement().as_slice().to_vec())
    }
}
