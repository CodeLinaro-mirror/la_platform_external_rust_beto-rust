// Copyright 2025 Google LLC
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

use crate::fused_discovery_engine::endpoint_id;
use crate::scan_controller::discovery_credential::EncryptedMetadata;
use np_adv::credential::matched::{MatchedMetadataDecryptionError, ReferencedMatchedCredential};
use np_adv::extended::data_elements::actions::ActionIdOutOfRange;
use np_adv::extended::data_elements::{ActionsDeserializationError, TxPowerMalformed};
use np_adv::extended::deserialize::data_element::DataElementParseError;
use np_adv::legacy::data_elements::DataElementDeserializeError;
use np_adv::AdvDeserializationError;
use std::convert::Infallible;

/// [`AdvDecodeError`] aggregate errors of decoding advertisements.
#[derive(Debug)]
pub(crate) enum AdvDecodeError {
    NoMatchingCredentials,
    AdvDeserializationError(AdvDeserializationError),
    MatchedMetadataDecryptionError,
    DataElementDeserializeError(DataElementDeserializeError),
    DataElementParseError(DataElementParseError),
    ActionsDeserializationError(ActionsDeserializationError),
    ActionIdOutOfRange(ActionIdOutOfRange),
    TxPowerMalformed(TxPowerMalformed),
    EndPointIdParseError(endpoint_id::ParseError),
    Infallible,
}

impl From<AdvDeserializationError> for AdvDecodeError {
    fn from(error: AdvDeserializationError) -> Self {
        Self::AdvDeserializationError(error)
    }
}

impl From<Infallible> for AdvDecodeError {
    fn from(_value: Infallible) -> Self {
        Self::Infallible
    }
}

impl From<MatchedMetadataDecryptionError<ReferencedMatchedCredential<'_, EncryptedMetadata>>>
    for AdvDecodeError
{
    fn from(
        _value: MatchedMetadataDecryptionError<ReferencedMatchedCredential<'_, EncryptedMetadata>>,
    ) -> Self {
        Self::MatchedMetadataDecryptionError
    }
}

impl From<DataElementDeserializeError> for AdvDecodeError {
    fn from(error: DataElementDeserializeError) -> Self {
        Self::DataElementDeserializeError(error)
    }
}

impl From<DataElementParseError> for AdvDecodeError {
    fn from(error: DataElementParseError) -> Self {
        Self::DataElementParseError(error)
    }
}

impl From<ActionsDeserializationError> for AdvDecodeError {
    fn from(error: ActionsDeserializationError) -> Self {
        Self::ActionsDeserializationError(error)
    }
}

impl From<ActionIdOutOfRange> for AdvDecodeError {
    fn from(value: ActionIdOutOfRange) -> Self {
        Self::ActionIdOutOfRange(value)
    }
}

impl From<TxPowerMalformed> for AdvDecodeError {
    fn from(error: TxPowerMalformed) -> Self {
        Self::TxPowerMalformed(error)
    }
}

impl From<endpoint_id::ParseError> for AdvDecodeError {
    fn from(value: endpoint_id::ParseError) -> Self {
        Self::EndPointIdParseError(value)
    }
}
