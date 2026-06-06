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

//! Wrapper around V0 advertisement builders to allow for
//! packet flavoring to be determined at run-time instead of compile-time.

use crypto_provider::CryptoProvider;
use np_adv::legacy::serialize::{LdtEncoder, UnencryptedEncoder};

/// Re-export all the goodies in `np_adv_dynamic`'s handling
/// of legacy advs for use internal to this crate.
pub(crate) use np_adv_dynamic::legacy::*;

pub enum BoxedIdentityGenerator {
    Unencrypted,
    LdtIdentity(LdtIdentityGenerator),
}

impl From<LdtIdentityGenerator> for BoxedIdentityGenerator {
    fn from(ldt_identity_generator: LdtIdentityGenerator) -> Self {
        BoxedIdentityGenerator::LdtIdentity(ldt_identity_generator)
    }
}

pub struct LdtIdentityGenerator {
    credential: np_adv::credential::v0::V0BroadcastCredential,
    salt: ldt_np_adv::V0Salt,
}

impl LdtIdentityGenerator {
    pub fn new(
        credential: np_adv::credential::v0::V0BroadcastCredential,
        salt: ldt_np_adv::V0Salt,
    ) -> Self {
        Self { credential, salt }
    }
    pub fn generate_boxed_encoder<C: CryptoProvider>(self) -> BoxedEncoder<C> {
        BoxedEncoder::LdtEncrypted(LdtEncoder::<C>::new(self.salt, &self.credential))
    }
}

#[derive(Default)]
pub struct NeedsSaltError {}

impl BoxedIdentityGenerator {
    pub fn generate_boxed_encoder<C: CryptoProvider>(self) -> BoxedEncoder<C> {
        match self {
            BoxedIdentityGenerator::Unencrypted => BoxedEncoder::Unencrypted(UnencryptedEncoder),
            BoxedIdentityGenerator::LdtIdentity(ldt_generator) => {
                ldt_generator.generate_boxed_encoder()
            }
        }
    }
}
