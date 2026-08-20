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

use crate::helpers::write_vlq_u128;
use crate::v0::{
    de_type::{DeType, HasDEType},
    deserialize::data_element::DeserializedDataElement,
    salt::DeSalt,
    serialize::WriteDataElement,
};
use alloc::vec::Vec;
use core::marker::PhantomData;
use crypto_provider::CryptoProvider;
use sink::Sink;
use ssh_filter::Sshf16FilterWrapper;
use tinyvec::ArrayVec;

/// A Standard Data Element containing a Saved Device Filter (Type 0x0C).
pub struct SavedDeviceFilterDataElement<C: CryptoProvider> {
    public_keys: Vec<Vec<u8>>,
    service_ids: Vec<u128>,
    _crypto: PhantomData<C>,
}

impl<C: CryptoProvider> SavedDeviceFilterDataElement<C> {
    /// Builds a new SavedDeviceFilterDataElement.
    pub fn new(public_keys: Vec<Vec<u8>>, service_ids: Vec<u128>) -> Self {
        Self { public_keys, service_ids, _crypto: PhantomData }
    }
}

impl<C: CryptoProvider> HasDEType for SavedDeviceFilterDataElement<C> {
    const DE_TYPE: DeType = DeType::const_from(0x0C);
}

impl<C: CryptoProvider> WriteDataElement for SavedDeviceFilterDataElement<C> {
    type Salt = DeSalt;

    fn write_de_contents<S: Sink<u8>>(&self, salt: Self::Salt, sink: &mut S) -> Option<()> {
        let filter_salt = salt.derive::<2, C>()?;

        let mut inputs = Vec::with_capacity(self.public_keys.len() * self.service_ids.len());
        for pub_key in &self.public_keys {
            for &service_id in &self.service_ids {
                let mut input = pub_key.clone();
                let mut leb_bytes = ArrayVec::<[u8; 20]>::new();
                let _ = write_vlq_u128(service_id, &mut leb_bytes)?;
                input.extend_from_slice(&leb_bytes);
                inputs.push(input);
            }
        }

        let filter = Sshf16FilterWrapper::build_from_public_keys(&inputs, &filter_salt).ok()?;
        sink.try_extend_from_slice(&filter.to_bytes())
    }
}

/// Errors that can occur when deserializing a Saved Device Filter DE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedDeviceFilterDeserializationError {
    /// Missing salt in the containing section.
    MissingSalt,
    /// Deserialization failed due to malformed SSHF format.
    MalformedFilter,
}

/// A deserialized Saved Device Filter DE.
pub struct DeserializedSavedDeviceFilterDE {
    filter: Sshf16FilterWrapper,
    de_salt: DeSalt,
}

impl DeserializedSavedDeviceFilterDE {
    /// Checks if this filter contains a pair of public key and service ID.
    pub fn contains_key<C: CryptoProvider>(&self, pub_key: &[u8], service_id: u128) -> bool {
        let filter_salt = match self.de_salt.derive::<2, C>() {
            Some(salt) => salt,
            None => return false,
        };
        let mut input = pub_key.to_vec();
        let mut leb_bytes = ArrayVec::<[u8; 20]>::new();
        if write_vlq_u128(service_id, &mut leb_bytes).is_none() {
            return false;
        }
        input.extend_from_slice(&leb_bytes);

        self.filter.contains_key(&input, &filter_salt)
    }

    /// Access the raw SSHF16 hashes inside the filter.
    pub fn hashes(&self) -> &[u16] {
        &self.filter.hashes
    }
}

impl HasDEType for DeserializedSavedDeviceFilterDE {
    const DE_TYPE: DeType = DeType::const_from(0x0C);
}

impl<'adv> DeserializedDataElement<'adv> for DeserializedSavedDeviceFilterDE {
    type DeserializationError = SavedDeviceFilterDeserializationError;

    fn try_deserialize(
        maybe_salt: Option<&DeSalt>,
        contents: &'adv [u8],
    ) -> Result<Self, Self::DeserializationError> {
        let de_salt = maybe_salt.ok_or(SavedDeviceFilterDeserializationError::MissingSalt)?;
        let filter = Sshf16FilterWrapper::from_bytes(contents)
            .map_err(|_| SavedDeviceFilterDeserializationError::MalformedFilter)?;
        Ok(Self { filter, de_salt: *de_salt })
    }
}
