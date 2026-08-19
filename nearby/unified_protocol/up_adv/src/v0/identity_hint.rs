// Copyright 2024 Google LLC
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

//! Identity Hint support.

#[cfg(any(test, feature = "devtools"))]
use crypto_provider::{CryptoRng, FromCryptoRng};

/// The length of the Identity Hint in bytes.
pub const IDENTITY_HINT_LEN: usize = 1;

/// Identity Hint Types (low 4 bits of the identity hint byte).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityType {
    /// No type hint is available.
    None = 0x0,
    /// The identity is not scoped to contacts.
    NotContacts = 0x1,
    /// The identity is scoped to contacts.
    Contacts = 0x2,
    /// The identity is for a temporary credential.
    Temporary = 0x3,
}

impl IdentityType {
    /// Parses an IdentityType from a byte (only considers low 4 bits).
    pub fn from_byte(byte: u8) -> Option<Self> {
        match byte & 0x0F {
            0x0 => Some(Self::None),
            0x1 => Some(Self::NotContacts),
            0x2 => Some(Self::Contacts),
            0x3 => Some(Self::Temporary),
            _ => None, // Reserved values
        }
    }

    /// Returns the 4-bit value of the IdentityType.
    pub fn value(&self) -> u8 {
        *self as u8
    }
}

/// A 1-byte Identity Hint.
/// High 4 bits: Random entropy.
/// Low 4 bits: Identity Type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdentityHint(u8);

impl IdentityHint {
    /// Creates a new IdentityHint.
    pub fn new(entropy: u8, identity_type: IdentityType) -> Self {
        let entropy_bits = entropy & 0xF0;
        let type_bits = identity_type.value();
        Self(entropy_bits | type_bits)
    }

    /// Parses an IdentityHint from a byte.
    pub fn from_byte(byte: u8) -> Self {
        Self(byte)
    }

    /// Returns the raw byte value.
    pub fn as_u8(&self) -> u8 {
        self.0
    }

    /// Returns the entropy bits (high 4 bits, low 4 bits zeroed).
    pub fn entropy(&self) -> u8 {
        self.0 & 0xF0
    }

    /// Returns the IdentityType, if valid.
    pub fn identity_type(&self) -> Option<IdentityType> {
        IdentityType::from_byte(self.0)
    }
}

#[cfg(any(test, feature = "devtools"))]
impl FromCryptoRng for IdentityHint {
    fn new_random<R: CryptoRng>(rng: &mut R) -> Self {
        let byte: u8 = rng.gen();
        Self::new(byte, IdentityType::None)
    }
}
