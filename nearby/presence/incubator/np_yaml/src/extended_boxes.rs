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

//! Wrapper around V1 advertisement builders to allow for salts and
//! packet flavoring to be determined at run-time instead of compile-time.

use crypto_provider::{CryptoProvider, CryptoRng};
use np_adv::extended::de_type::DeType;
use np_adv::extended::salt::DeSalt;
use np_adv::extended::serialize::*;

/// Re-export all the goodies in `np_adv_dynamic`'s handling
/// of legacy advs for use internal to this crate.
pub(crate) use np_adv_dynamic::extended::*;

pub enum VerificationType {
    Mic,
}

pub enum IdentityType {
    PublicIdentity,
    Encrypted(VerificationType),
}

pub struct EncryptedEncoderGenerator {
    encryption_type: VerificationType,
    credential: np_adv::credential::v1::V1BroadcastCredential,
}

impl EncryptedEncoderGenerator {
    pub fn from_encryption_type_and_credential(
        encryption_type: VerificationType,
        credential: np_adv::credential::v1::V1BroadcastCredential,
    ) -> Self {
        Self { encryption_type, credential }
    }

    pub fn generate_boxed_identity<C: CryptoProvider>(self) -> BoxedEncoder {
        let mut rng = C::CryptoRng::new();
        let encryption_type = &self.encryption_type;
        let broadcast_crypto_material = self.credential;

        match encryption_type {
            VerificationType::Mic => {
                // TODO generate either form of salt
                let wrapped = MicEncryptedSectionEncoder::<_>::new_with_salt::<C>(
                    rng.gen::<np_hkdf::v1_salt::ExtendedV1Salt>().into(),
                    &broadcast_crypto_material,
                );
                BoxedEncoder::MicEncrypted(wrapped)
            }
        }
    }
}

pub enum BoxedEncoderGenerator {
    Unencrypted,
    Encrypted(EncryptedEncoderGenerator),
}

impl From<EncryptedEncoderGenerator> for BoxedEncoderGenerator {
    fn from(generator: EncryptedEncoderGenerator) -> Self {
        BoxedEncoderGenerator::Encrypted(generator)
    }
}

impl BoxedEncoderGenerator {
    pub fn generate_boxed_identity<C: CryptoProvider>(self) -> BoxedEncoder {
        match self {
            BoxedEncoderGenerator::Unencrypted => BoxedEncoder::Unencrypted,
            BoxedEncoderGenerator::Encrypted(encrypted_generator) => {
                encrypted_generator.generate_boxed_identity::<C>()
            }
        }
    }
}

/// Trait object wrapper for DynWriteDataElement instances
pub struct BoxedWriteDataElement {
    wrapped: Box<dyn DynWriteDataElement>,
}

impl BoxedWriteDataElement {
    /// Constructs a new `BoxedWriteDataElement` from a `WriteDataElement`
    /// whose trait impl is valid for a `'static` lifetime.
    pub fn new<D: WriteDataElement + 'static>(wrapped: D) -> Self
    where
        <D as np_adv::extended::serialize::WriteDataElement>::Salt:
            np_adv_dynamic::extended::TryCoerceSalt,
    {
        let wrapped = Box::new(wrapped);
        Self { wrapped }
    }
}

impl DynWriteDataElement for BoxedWriteDataElement {
    fn de_type(&self) -> DeType {
        self.wrapped.de_type()
    }

    fn write_de_contents(
        &self,
        salt: Option<DeSalt>,
        sink: DynSink,
    ) -> Result<(), BoxedWriteDataElementError> {
        self.wrapped.write_de_contents(salt, sink)
    }
}

impl From<np_adv::shared_data::TxPower> for BoxedWriteDataElement {
    fn from(tx_power: np_adv::shared_data::TxPower) -> Self {
        BoxedWriteDataElement::new::<np_adv::extended::data_elements::TxPowerDataElement>(
            tx_power.into(),
        )
    }
}

impl From<np_adv::shared_data::DeviceInfo> for BoxedWriteDataElement {
    fn from(device_info: np_adv::shared_data::DeviceInfo) -> Self {
        BoxedWriteDataElement::new::<np_adv::extended::data_elements::DeviceInfoDataElement>(
            device_info.into(),
        )
    }
}

impl From<np_adv::shared_data::ContextSyncSeqNum> for BoxedWriteDataElement {
    fn from(context_sync_sequence_num: np_adv::shared_data::ContextSyncSeqNum) -> Self {
        BoxedWriteDataElement::new::<np_adv::extended::data_elements::ContextSyncSeqNumDataElement>(
            context_sync_sequence_num.into(),
        )
    }
}

impl From<np_adv::extended::data_elements::ActionsDataElement> for BoxedWriteDataElement {
    fn from(data: np_adv::extended::data_elements::ActionsDataElement) -> Self {
        BoxedWriteDataElement::new(data)
    }
}
